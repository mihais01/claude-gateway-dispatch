//! Step 4 tests: SQLite persistence and recovery, dedupe, rate limiting, audit, WebSocket.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::Router;
use crc_backend::{
    build_local_router, build_remote_router, new_state_with, open_persistent_state, Config,
    PromptSubmissionRequest, PromptSubmitOutcome, PromptSubmitter,
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;

const LOOPBACK: &str = "127.0.0.1:50000";

fn base_config() -> Config {
    Config {
        interaction_ttl_ms: 5000,
        pairing_ttl_ms: 5000,
        prompt_confirm_timeout_ms: 60_000,
        automation_submit_timeout_ms: 2000,
        ..Config::default()
    }
}

fn temp_db_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("crc-step4-tests");
    let _ = std::fs::create_dir_all(&dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = dir.join(format!("{name}-{}-{nanos}.sqlite3", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn cleanup_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

struct NoopSubmitter;

impl PromptSubmitter for NoopSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async { Err("unused".to_string()) })
    }
}

/// Never completes: keeps a prompt in SENDING across simulated restart.
struct BlockingSubmitter;

impl PromptSubmitter for BlockingSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(std::future::pending())
    }
}

async fn send(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
    addr: &str,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    for (key, value) in headers {
        builder = builder.header(*key, *value);
    }
    let body = match body {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    let mut req = builder.body(body).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(addr.parse::<SocketAddr>().unwrap()));
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

async fn send_json(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
    addr: &str,
) -> (StatusCode, Value) {
    let (status, _, bytes) = send(router, method, uri, headers, body, addr).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn hook_payload(session_id: &str, event: &str, extra: Value) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "cwd": "C:\\\\work\\\\demo-project",
        "transcript_path": "C:\\\\work\\\\demo-project\\\\transcript.jsonl",
        "hook_event_name": event,
    });
    if let Some(extra_obj) = extra.as_object() {
        for (k, v) in extra_obj {
            payload[k] = v.clone();
        }
    }
    payload
}

async fn hook(router: &Router, session_id: &str, event: &str, extra: Value) -> Value {
    let payload = hook_payload(session_id, event, extra);
    let (status, body) = send_json(
        router,
        Method::POST,
        "/api/v1/hooks/ingest",
        &[],
        Some(&payload),
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn wait_prompt_status(router: &Router, prompt_id: &str, expected: &str) -> Value {
    for _ in 0..300 {
        let (status, body) = send_json(
            router,
            Method::GET,
            &format!("/api/v1/prompts/{prompt_id}"),
            &[],
            None,
            LOOPBACK,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        if body["prompt"]["status"] == expected {
            return body["prompt"].clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("prompt did not reach status {expected}");
}

async fn create_challenge(local: &Router) -> String {
    let (status, challenge) = send_json(
        local,
        Method::POST,
        "/api/v1/pairing/challenges",
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    challenge["code"].as_str().unwrap().to_string()
}

async fn pair_device(local: &Router, remote: &Router, name: &str) -> (String, String) {
    let code = create_challenge(local).await;
    let (status, paired) = send_json(
        remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({ "code": code, "device_name": name })),
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    (
        paired["device_id"].as_str().unwrap().to_string(),
        paired["token"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn persists_and_recovers_state_across_restart() {
    let path = temp_db_path("recovery");
    let config = base_config();
    let (state1, _rx1) = open_persistent_state(config.clone(), Arc::new(BlockingSubmitter), &path)
        .await
        .unwrap();
    let local1 = build_local_router(state1.clone());
    let remote1 = build_remote_router(state1.clone());

    // Pair a device and leave another challenge unused across restart.
    let (device_id, token) = pair_device(&local1, &remote1, "Persisted phone").await;
    let pending_code = create_challenge(&local1).await;

    hook(
        &local1,
        "s-persist",
        "SessionStart",
        json!({"source": "startup"}),
    )
    .await;
    hook(
        &local1,
        "s-persist",
        "UserPromptSubmit",
        json!({"prompt": "Persist this session", "prompt_id": "p-1"}),
    )
    .await;
    hook(
        &local1,
        "s-persist",
        "PreToolUse",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo persisted"},
            "tool_use_id": "call-persist-1"
        }),
    )
    .await;
    let request = hook(
        &local1,
        "s-persist",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo needs approval"},
            "prompt_id": "p-1"
        }),
    )
    .await;
    let interaction_id = request["interaction_id"].as_str().unwrap().to_string();
    let (_, pending) = send_json(
        &local1,
        Method::GET,
        "/api/v1/interactions?status=pending",
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(pending["interactions"].as_array().unwrap().len(), 1);

    let (status, created) = send_json(
        &local1,
        Method::POST,
        "/api/v1/sessions/s-persist/prompts",
        &[],
        Some(&json!({"prompt": "will be interrupted", "client_request_id": "recover-1"})),
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let prompt_id = created["prompt"]["id"].as_str().unwrap().to_string();
    wait_prompt_status(&local1, &prompt_id, "SENDING").await;

    let (_, before_sessions) = send_json(
        &local1,
        Method::GET,
        "/api/v1/sessions",
        &[],
        None,
        LOOPBACK,
    )
    .await;
    let cursor_before = before_sessions["cursor"].as_u64().unwrap();

    // Simulate process stop (pool closed) and start a new instance on the same DB.
    state1.close_store().await;
    drop(local1);
    drop(remote1);

    let (state2, _rx2) = open_persistent_state(config, Arc::new(BlockingSubmitter), &path)
        .await
        .unwrap();
    let local2 = build_local_router(state2.clone());
    let remote2 = build_remote_router(state2.clone());

    // Device token survived the restart.
    let bearer = format!("Bearer {token}");
    let (status, sessions) = send_json(
        &remote2,
        Method::GET,
        "/api/v1/sessions",
        &[("authorization", bearer.as_str())],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cursor_after = sessions["cursor"].as_u64().unwrap();
    assert!(
        cursor_after > cursor_before,
        "recovery events should advance the sequence"
    );
    let session = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "s-persist")
        .unwrap();
    assert_eq!(session["state"], "DISCONNECTED");
    assert_eq!(session["last_prompt"], "Persist this session");
    assert!(session["pending_interaction"].is_null());

    // Pending interaction became EXPIRED (its hook connection is gone).
    let (status, detail) = send_json(
        &local2,
        Method::GET,
        &format!("/api/v1/interactions/{interaction_id}"),
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["interaction"]["status"], "EXPIRED");
    assert!(detail["interaction"]["resolved_at"].as_u64().is_some());

    // In-flight prompt became DELIVERY_UNCERTAIN and is not auto-resent.
    let (_, prompt) = send_json(
        &local2,
        Method::GET,
        &format!("/api/v1/prompts/{prompt_id}"),
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(prompt["prompt"]["status"], "DELIVERY_UNCERTAIN");
    assert!(prompt["prompt"]["detail"]
        .as_str()
        .unwrap()
        .contains("backend restarted"));

    // Unused pairing challenge survived restart and can still be completed once.
    let (status, paired2) = send_json(
        &remote2,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": pending_code, "device_name": "After restart"})),
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(paired2["device_name"], "After restart");

    // Hook dedupe keys persisted: duplicate PreToolUse is ignored after restart.
    let duplicate = hook(
        &local2,
        "s-persist",
        "PreToolUse",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo persisted"},
            "tool_use_id": "call-persist-1"
        }),
    )
    .await;
    assert_eq!(duplicate["duplicate"], true);
    let (_, after_dup) = send_json(
        &local2,
        Method::GET,
        "/api/v1/sessions",
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(after_dup["cursor"], cursor_after);

    // Audit entries survived restart.
    let (status, audit) = send_json(
        &local2,
        Method::GET,
        "/api/v1/audit?limit=50",
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let actions: Vec<&str> = audit["audit"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    assert!(actions.contains(&"device.paired"));
    assert!(actions.contains(&"prompt.queued"));
    assert!(actions.contains(&"pairing.challenge_created"));

    // A second device still exists and can revoke itself or be revoked locally.
    let (_, devices) =
        send_json(&local2, Method::GET, "/api/v1/devices", &[], None, LOOPBACK).await;
    assert_eq!(devices["devices"].as_array().unwrap().len(), 2);
    let (status, _, _) = send(
        &local2,
        Method::DELETE,
        &format!("/api/v1/devices/{device_id}"),
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    state2.close_store().await;
    drop(local2);
    drop(remote2);
    cleanup_db(&path);
}

#[tokio::test]
async fn hook_dedupe_and_state_machine_and_audit() {
    let (state, _rx) = new_state_with(base_config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);

    let first = hook(
        &router,
        "s-dedupe",
        "SessionStart",
        json!({"source": "startup"}),
    )
    .await;
    assert!(first.get("duplicate").is_none());
    let prompt = json!({"prompt": "unique prompt", "prompt_id": "dedupe-p1"});
    let a = hook(&router, "s-dedupe", "UserPromptSubmit", prompt.clone()).await;
    let b = hook(&router, "s-dedupe", "UserPromptSubmit", prompt.clone()).await;
    assert_eq!(b["duplicate"], true);
    assert_eq!(a["seq"], b["seq"]);

    let tool = json!({
        "tool_name": "Bash",
        "tool_input": {"command": "echo one"},
        "tool_use_id": "tool-dedupe-1"
    });
    let a = hook(&router, "s-dedupe", "PreToolUse", tool.clone()).await;
    let b = hook(&router, "s-dedupe", "PreToolUse", tool.clone()).await;
    assert_eq!(b["duplicate"], true);
    assert_eq!(a["seq"], b["seq"]);
    let different = hook(
        &router,
        "s-dedupe",
        "PreToolUse",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo one"},
            "tool_use_id": "tool-dedupe-2"
        }),
    )
    .await;
    assert!(different.get("duplicate").is_none());

    // Events without strong identifiers are never deduplicated.
    let n1 = hook(
        &router,
        "s-dedupe",
        "Notification",
        json!({"message": "Claude needs your permission", "notification_type": "permission_prompt"}),
    )
    .await;
    let n2 = hook(
        &router,
        "s-dedupe",
        "Notification",
        json!({"message": "Claude needs your permission", "notification_type": "permission_prompt"}),
    )
    .await;
    assert!(n1.get("duplicate").is_none());
    assert!(n2.get("duplicate").is_none());
    assert_ne!(n1["seq"], n2["seq"]);

    let (_, sessions) = send_json(
        &router,
        Method::GET,
        "/api/v1/sessions",
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(sessions["cursor"], n2["seq"]);
    let (_, audit) = send_json(&router, Method::GET, "/api/v1/audit", &[], None, LOOPBACK).await;
    assert!(audit["audit"].is_array());

    // State graph sanity.
    use crc_backend::SessionState;
    assert!(SessionState::Starting.can_transition_to(SessionState::Idle));
    assert!(SessionState::Running.can_transition_to(SessionState::WaitingForPermission));
    assert!(SessionState::WaitingForPermission.can_transition_to(SessionState::Running));
    assert!(SessionState::Running.can_transition_to(SessionState::Completed));
    assert!(SessionState::Closed.can_transition_to(SessionState::Running));
    assert!(!SessionState::WaitingForPlanApproval.can_transition_to(SessionState::Starting));
}

#[tokio::test]
async fn pairing_rate_limit_blocks_failures_per_ip_and_globally() {
    let mut config = base_config();
    config.pairing_rate_limit_attempts = 3;
    config.pairing_rate_limit_window_ms = 60_000;
    config.pairing_global_rate_limit_attempts = 100;
    let (state, _rx) = new_state_with(config, Arc::new(NoopSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);

    let valid_code = create_challenge(&local).await;
    let ip_a = "203.0.113.5:40000";
    let ip_b = "203.0.113.6:40000";

    for _ in 0..3 {
        let (status, _, _) = send(
            &remote,
            Method::POST,
            "/api/v1/pair/complete",
            &[],
            Some(&json!({"code": "AAAA-AAAA", "device_name": "Phone"})),
            ip_a,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    // Fourth attempt from the same IP is rejected before evaluating the valid code.
    let (status, headers, _) = send(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": valid_code, "device_name": "Phone"})),
        ip_a,
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(headers.get("retry-after").is_some());

    // A different IP can still complete the challenge.
    let (status, paired) = send_json(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": valid_code, "device_name": "Phone B"})),
        ip_b,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(paired["device_name"], "Phone B");

    let (_, audit) = send_json(&local, Method::GET, "/api/v1/audit", &[], None, LOOPBACK).await;
    let actions: Vec<&str> = audit["audit"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    assert!(actions.contains(&"pairing.rate_limited"));

    // Global failure limit across IPs.
    let mut global_config = base_config();
    global_config.pairing_rate_limit_attempts = 100;
    global_config.pairing_global_rate_limit_attempts = 2;
    global_config.pairing_rate_limit_window_ms = 60_000;
    let (gstate, _grx) = new_state_with(global_config, Arc::new(NoopSubmitter));
    let glocal = build_local_router(gstate.clone());
    let gremote = build_remote_router(gstate);
    for ip in ["203.0.113.10:4000", "203.0.113.11:4000"] {
        let (status, _, _) = send(
            &gremote,
            Method::POST,
            "/api/v1/pair/complete",
            &[],
            Some(&json!({"code": "BBBB-BBBB", "device_name": "Phone"})),
            ip,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let code = create_challenge(&glocal).await;
    let (status, _, _) = send(
        &gremote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": code, "device_name": "Phone"})),
        "203.0.113.12:4000",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

// ---------------------------------------------------------------------------
// WebSocket
// ---------------------------------------------------------------------------

type TestWs = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn ws_connect(url: &str, token: Option<&str>) -> Result<TestWs, String> {
    let mut request = url.into_client_request().map_err(|e| e.to_string())?;
    if let Some(token) = token {
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {token}")
                .parse()
                .map_err(|e| format!("{e}"))?,
        );
    }
    let (ws, _response) = connect_async(request).await.map_err(|e| e.to_string())?;
    Ok(ws)
}

async fn ws_read_json(ws: &mut TestWs) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("websocket message timed out")
            .expect("websocket closed unexpectedly")
            .expect("websocket read error");
        match message {
            Message::Text(text) => {
                return serde_json::from_str(&text).expect("websocket JSON frame");
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(frame) => panic!("websocket closed: {frame:?}"),
            _ => continue,
        }
    }
}

#[tokio::test]
async fn websocket_auth_snapshot_events_resume_ping_and_revocation() {
    let (state, _rx) = new_state_with(base_config(), Arc::new(NoopSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state.clone());
    let (device_id, token) = pair_device(&local, &remote, "WS phone").await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, build_remote_router(state))
            .await
            .unwrap();
    });

    // Unauthenticated handshake must fail.
    let unauth = ws_connect(&format!("ws://{addr}/api/v1/ws"), None).await;
    assert!(unauth.is_err(), "websocket handshake must require auth");

    let mut ws = ws_connect(&format!("ws://{addr}/api/v1/ws?since=0"), Some(&token))
        .await
        .unwrap();
    let snapshot = ws_read_json(&mut ws).await;
    assert_eq!(snapshot["type"], "snapshot");
    assert_eq!(snapshot["cursor"], 0);
    assert_eq!(snapshot["auth"]["device_name"], "WS phone");
    assert!(snapshot["events"].as_array().unwrap().is_empty());

    // Application-level ping/pong.
    ws.send(Message::Text(r#"{"type":"ping"}"#.into()))
        .await
        .unwrap();
    let pong = ws_read_json(&mut ws).await;
    assert_eq!(pong["type"], "pong");

    // Live event arrives over WebSocket.
    hook(
        &local,
        "ws-session",
        "SessionStart",
        json!({"source": "startup"}),
    )
    .await;
    let live = ws_read_json(&mut ws).await;
    assert_eq!(live["type"], "event");
    assert_eq!(live["event"]["seq"], 1);
    assert_eq!(live["event"]["kind"], "SessionStarted");
    ws.close(None).await.unwrap();

    // More events while disconnected; reconnect with since=1 resumes from cursor.
    hook(
        &local,
        "ws-session",
        "UserPromptSubmit",
        json!({"prompt": "resume me", "prompt_id": "ws-p1"}),
    )
    .await;
    let mut ws = ws_connect(&format!("ws://{addr}/api/v1/ws?since=1"), Some(&token))
        .await
        .unwrap();
    let resumed = ws_read_json(&mut ws).await;
    assert_eq!(resumed["type"], "snapshot");
    assert_eq!(resumed["cursor"], 2);
    let events = resumed["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["seq"], 2);
    assert_eq!(events[0]["kind"], "PromptSubmitted");

    // Revoking the device closes the WebSocket after a revoked frame.
    let (status, _, _) = send(
        &local,
        Method::DELETE,
        &format!("/api/v1/devices/{device_id}"),
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let revoked = ws_read_json(&mut ws).await;
    assert_eq!(revoked["type"], "revoked");
    let closed = tokio::time::timeout(Duration::from_secs(5), ws.next()).await;
    match closed {
        Ok(None) | Ok(Some(Ok(Message::Close(_)))) | Ok(Some(Err(_))) => {}
        other => panic!("expected websocket close after revocation, got {other:?}"),
    }
    server.abort();
}

#[tokio::test]
async fn websocket_and_sse_resume_events_beyond_memory_ring_with_sqlite() {
    let path = temp_db_path("resume");
    let (state, _rx) = open_persistent_state(base_config(), Arc::new(NoopSubmitter), &path)
        .await
        .unwrap();
    let local = build_local_router(state.clone());

    // Generate more events than the 500-event in-memory ring keeps.
    for index in 0..505 {
        hook(
            &local,
            "ring-session",
            "Notification",
            json!({"message": format!("event {index}"), "notification_type": "idle_prompt"}),
        )
        .await;
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_state = state.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, build_local_router(server_state))
            .await
            .unwrap();
    });

    let mut ws = ws_connect(&format!("ws://{addr}/api/v1/ws?since=0"), None)
        .await
        .unwrap();
    let snapshot = ws_read_json(&mut ws).await;
    let events = snapshot["events"].as_array().unwrap();
    assert_eq!(snapshot["type"], "snapshot");
    assert_eq!(snapshot["cursor"], 505);
    assert_eq!(
        events.len(),
        505,
        "durable backlog must include events older than ring"
    );
    assert_eq!(events[0]["seq"], 1);
    assert_eq!(events[504]["seq"], 505);
    ws.close(None).await.unwrap();
    server.abort();

    // SSE snapshot with since=0 also uses the durable backlog.
    let req = Request::get("/api/v1/events?since=0")
        .body(Body::empty())
        .unwrap();
    let res = local.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();
    let frame = tokio::time::timeout(Duration::from_secs(3), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    let data_line = text
        .lines()
        .find(|line| line.starts_with("data: "))
        .expect("snapshot data line");
    let snapshot: Value = serde_json::from_str(data_line.trim_start_matches("data: ")).unwrap();
    assert_eq!(snapshot["events"].as_array().unwrap().len(), 505);

    state.close_store().await;
    cleanup_db(&path);
}
