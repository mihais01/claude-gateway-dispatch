//! Read APIs, SSE/WebSocket streaming, and health.

use crate::auth::AuthDevice;
use crate::conversation::{read_conversation_page, ConversationError};
use crate::interactions::pending_interactions;
use crate::model::*;
use crate::state::*;
use axum::{
    body::Body,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Extension, Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    Json,
};
use futures_util::SinkExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::sync::broadcast;
use tokio_stream::{
    wrappers::{errors::BroadcastStreamRecvError, BroadcastStream},
    Stream, StreamExt,
};

pub(crate) async fn dashboard() -> Html<&'static str> {
    Html(include_str!("dashboard.html"))
}

fn static_asset(bytes: &'static [u8], content_type: &'static str) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .header("x-content-type-options", "nosniff")
        .body(Body::from(bytes.to_vec()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub(crate) async fn favicon_ico() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/favicon.ico"),
        "image/x-icon",
    )
}

pub(crate) async fn favicon_svg() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/favicon.svg"),
        "image/svg+xml",
    )
}

pub(crate) async fn apple_touch_icon() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/apple-touch-icon.png"),
        "image/png",
    )
}

pub(crate) async fn icon_192() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/icon-192.png"),
        "image/png",
    )
}

pub(crate) async fn icon_512() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/icon-512.png"),
        "image/png",
    )
}

pub(crate) async fn icon_maskable_512() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/icon-maskable-512.png"),
        "image/png",
    )
}

pub(crate) async fn web_manifest() -> Response {
    static_asset(
        include_bytes!("../../../assets/branding/manifest.webmanifest"),
        "application/manifest+json",
    )
}

pub(crate) async fn health(State(state): State<Arc<AppState>>) -> Response {
    let (database, healthy) = match &state.store {
        None => ("disabled", true),
        Some(store) => match store.health_check().await {
            Ok(()) => ("ok", true),
            Err(error) => {
                tracing::error!(error = %error, "database health check failed");
                ("unavailable", false)
            }
        },
    };
    let status = if healthy {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(json!({
            "status": if healthy { "ok" } else { "degraded" },
            "service": "claude-remote-control",
            "version": env!("CARGO_PKG_VERSION"),
            "api": "v1",
            "database": database,
            "uptime_ms": state.uptime_ms(),
        })),
    )
        .into_response()
}

pub(crate) async fn list_sessions(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.read().await;
    let mut sessions: Vec<Session> = inner
        .sessions
        .values()
        .filter(|session| !session.archived)
        .cloned()
        .collect();
    sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
    Json(json!({ "sessions": sessions, "cursor": inner.seq }))
}

pub(crate) async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let inner = state.inner.read().await;
    match inner.sessions.get(&id).filter(|session| !session.archived) {
        Some(session) => Json(json!({ "session": session })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "session_not_found", "message": "session not found" })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ConversationQuery {
    pub limit: Option<u32>,
    pub before: Option<String>,
    pub after: Option<String>,
}

pub(crate) async fn get_conversation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<ConversationQuery>,
) -> Response {
    if query.before.is_some() && query.after.is_some() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "invalid_request",
                "message": "before and after are mutually exclusive",
            })),
        )
            .into_response();
    }
    let transcript_path = {
        let inner = state.inner.read().await;
        match inner.sessions.get(&id) {
            Some(session) => session.transcript_path.clone(),
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "session_not_found", "message": "session not found" })),
                )
                    .into_response();
            }
        }
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 100) as usize;
    let before = query.before;
    let after = query.after;
    let session_id = id.clone();
    match tokio::task::spawn_blocking(move || {
        read_conversation_page(
            &session_id,
            &transcript_path,
            limit,
            before.as_deref(),
            after.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(page)) => Json(page).into_response(),
        Ok(Err(ConversationError::InvalidCursor)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "invalid_cursor",
                "message": "invalid conversation cursor",
            })),
        )
            .into_response(),
        Ok(Err(ConversationError::StaleCursor)) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "cursor_stale",
                "message": "conversation cursor is stale; reload the latest page",
            })),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(error = %error, session_id = %id, "conversation reader task failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "error": "internal_error",
                    "message": "conversation reader failed",
                })),
            )
                .into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct EventsQuery {
    pub since: Option<u64>,
}

fn parse_since(query: &EventsQuery, headers: &HeaderMap) -> Option<u64> {
    let header_since = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    query.since.or(header_since)
}

async fn build_snapshot(state: &Arc<AppState>, auth: &AuthDevice, since: Option<u64>) -> Value {
    let pending = pending_interactions(state).await;
    let backlog = state.events_for_resume(since).await;
    let inner = state.inner.read().await;
    let mut sessions: Vec<Session> = inner
        .sessions
        .values()
        .filter(|session| !session.archived)
        .cloned()
        .collect();
    sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
    json!({
        "type": "snapshot",
        "sessions": sessions,
        "events": backlog,
        "interactions": pending,
        "cursor": inner.seq,
        "auth": { "device_id": auth.id, "device_name": auth.name, "local": auth.local },
    })
}

pub(crate) async fn sse_events(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthDevice>,
    Query(query): Query<EventsQuery>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let since = parse_since(&query, &headers);

    // Subscribe before snapshotting so events that arrive during the snapshot
    // are not lost; the client deduplicates by sequence number.
    let rx = state.tx.subscribe();
    let rev_rx = state.revocations.subscribe();
    let device_valid = if auth.local {
        true
    } else {
        state.devices.read().await.values().any(|d| d.id == auth.id)
    };
    let snapshot = build_snapshot(&state, &auth, since).await;
    let cursor = snapshot["cursor"].as_u64().unwrap_or(0);
    let snapshot_json = snapshot.to_string();

    // All three streams yield Result<Option<SseEvent>, Infallible>:
    // Some(event) is forwarded, None terminates the stream (device revoked).
    let initial = tokio_stream::once(Ok::<Option<SseEvent>, Infallible>(Some(
        SseEvent::default().event("snapshot").data(snapshot_json),
    )));
    let live = BroadcastStream::new(rx).filter_map(move |msg| match msg {
        Ok(ev) if ev.seq > cursor => {
            let data = serde_json::to_string(&ev).unwrap_or_default();
            Some(Ok(Some(
                SseEvent::default()
                    .id(ev.seq.to_string())
                    .event("event")
                    .data(data),
            )))
        }
        Ok(_) => None,
        Err(BroadcastStreamRecvError::Lagged(missed)) => Some(Ok(Some(
            SseEvent::default()
                .event("resync")
                .data(json!({ "missed": missed }).to_string()),
        ))),
    });

    let device_id = auth.id.clone();
    let local = auth.local;
    let initial_revoked: Vec<Result<Option<SseEvent>, Infallible>> = if device_valid {
        Vec::new()
    } else {
        vec![Ok(None)]
    };
    let revoked = BroadcastStream::new(rev_rx).filter_map(move |msg| {
        if local {
            return None;
        }
        match msg {
            Ok(id) if id == device_id => Some(Ok(None)),
            // If revocation events lag, fail closed for this stream.
            Err(_) => Some(Ok(None)),
            _ => None,
        }
    });
    let revocation = tokio_stream::iter(initial_revoked).chain(revoked);

    let combined = initial
        .chain(live)
        .merge(revocation)
        .take_while(|item| matches!(item, Ok(Some(_))))
        .filter_map(|item| match item {
            Ok(Some(event)) => Some(Ok(event)),
            _ => None,
        });

    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

pub(crate) async fn ws_events(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthDevice>,
    Query(query): Query<EventsQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let since = parse_since(&query, &headers);
    ws.on_upgrade(move |socket| handle_ws(socket, state, auth, since))
}

type WsSender = futures_util::stream::SplitSink<WebSocket, Message>;

async fn send_json(sender: &mut WsSender, value: &Value) -> Result<(), ()> {
    let text = serde_json::to_string(value).map_err(|_| ())?;
    sender
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>, auth: AuthDevice, since: Option<u64>) {
    let (mut sender, mut receiver) = futures_util::StreamExt::split(socket);
    let mut rx = state.tx.subscribe();
    let mut rev_rx = state.revocations.subscribe();
    let device_valid = if auth.local {
        true
    } else {
        state.devices.read().await.values().any(|d| d.id == auth.id)
    };
    if !device_valid {
        let _ = send_json(&mut sender, &json!({ "type": "revoked" })).await;
        let _ = sender.close().await;
        return;
    }

    let snapshot = build_snapshot(&state, &auth, since).await;
    let mut cursor = snapshot["cursor"].as_u64().unwrap_or(0);
    if send_json(&mut sender, &snapshot).await.is_err() {
        return;
    }

    let mut interval = tokio::time::interval(Duration::from_secs(15));
    interval.tick().await;
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    if ev.seq > cursor {
                        cursor = ev.seq;
                        if send_json(&mut sender, &json!({ "type": "event", "event": ev })).await.is_err() {
                            break;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let snapshot = build_snapshot(&state, &auth, Some(cursor)).await;
                    cursor = snapshot["cursor"].as_u64().unwrap_or(cursor);
                    if send_json(&mut sender, &snapshot).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            rev = rev_rx.recv() => {
                if !auth.local {
                    match rev {
                        Ok(id) if id == auth.id => {
                            let _ = send_json(&mut sender, &json!({ "type": "revoked" })).await;
                            let _ = sender.close().await;
                            break;
                        }
                        Err(_) => {
                            // Fail closed if revocation notifications lag.
                            let _ = sender.close().await;
                            break;
                        }
                        _ => {}
                    }
                }
            }
            msg = futures_util::StreamExt::next(&mut receiver) => match msg {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(value) = serde_json::from_str::<Value>(&text) {
                        if value.get("type").and_then(Value::as_str) == Some("ping") {
                            let _ = send_json(&mut sender, &json!({ "type": "pong" })).await;
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = sender.send(Message::Pong(payload)).await;
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            },
            _ = interval.tick() => {
                if send_json(&mut sender, &json!({ "type": "ping" })).await.is_err() {
                    break;
                }
            }
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct AuditQuery {
    pub limit: Option<i64>,
}

pub(crate) async fn list_audit(
    State(state): State<Arc<AppState>>,
    Query(query): Query<AuditQuery>,
) -> Json<Value> {
    let limit = query.limit.unwrap_or(100);
    let audit = state.audit_entries(limit).await;
    Json(json!({ "audit": audit }))
}

// Keep handlers reachable for the router module.
pub(crate) use crate::auth::{
    auth_status, create_pairing_challenge, list_devices, pair_complete, revoke_device,
};
pub(crate) use crate::hooks::ingest_hook;
pub(crate) use crate::interactions::{get_interaction, respond_interaction};
pub(crate) use crate::prompts::{get_prompt, list_session_prompts, submit_prompt};
