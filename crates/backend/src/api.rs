//! Read APIs, SSE streaming, and router assembly.

use crate::auth::AuthDevice;
use crate::interactions::pending_interactions;
use crate::model::*;
use crate::state::*;
use axum::{
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio_stream::{
    wrappers::{errors::BroadcastStreamRecvError, BroadcastStream},
    Stream, StreamExt,
};

pub(crate) async fn dashboard() -> Html<&'static str> {
    Html(include_str!("dashboard.html"))
}

pub(crate) async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "claude-remote-control",
        "version": env!("CARGO_PKG_VERSION"),
        "api": "v1",
    }))
}

pub(crate) async fn list_sessions(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.read().await;
    let mut sessions: Vec<Session> = inner.sessions.values().cloned().collect();
    sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
    Json(json!({ "sessions": sessions, "cursor": inner.seq }))
}

pub(crate) async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let inner = state.inner.read().await;
    match inner.sessions.get(&id) {
        Some(session) => Json(json!({ "session": session })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "session_not_found", "message": "session not found" })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct EventsQuery {
    pub since: Option<u64>,
}

pub(crate) async fn sse_events(
    State(state): State<Arc<AppState>>,
    Extension(auth): Extension<AuthDevice>,
    Query(query): Query<EventsQuery>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let header_since = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let since = query.since.or(header_since);

    // Subscribe before snapshotting so events that arrive during the snapshot
    // are not lost; the client deduplicates by sequence number.
    let rx = state.tx.subscribe();
    let rev_rx = state.revocations.subscribe();
    let device_valid = if auth.local {
        true
    } else {
        state.devices.read().await.values().any(|d| d.id == auth.id)
    };
    let pending = pending_interactions(&state).await;

    let (snapshot_json, cursor) = {
        let inner = state.inner.read().await;
        let mut sessions: Vec<Session> = inner.sessions.values().cloned().collect();
        sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
        let backlog: Vec<Event> = match since {
            Some(s) => inner.events.iter().filter(|e| e.seq > s).cloned().collect(),
            None => inner
                .events
                .iter()
                .rev()
                .take(50)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
        };
        let snapshot = json!({
            "sessions": sessions,
            "events": backlog,
            "interactions": pending,
            "cursor": inner.seq,
            "auth": { "device_id": auth.id, "device_name": auth.name, "local": auth.local },
        });
        (snapshot.to_string(), inner.seq)
    };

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

// Keep handlers reachable for the router module.
pub(crate) use crate::auth::{
    auth_status, create_pairing_challenge, list_devices, pair_complete, revoke_device,
};
pub(crate) use crate::hooks::ingest_hook;
pub(crate) use crate::interactions::{get_interaction, respond_interaction};
pub(crate) use crate::prompts::{get_prompt, list_session_prompts, submit_prompt};
