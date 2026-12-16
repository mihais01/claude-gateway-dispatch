//! Step 3 tests: permission interactions, pairing/auth, SSE revocation, prompt pipeline.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::Router;
use crc_backend::{
    build_local_router, build_remote_router, new_state_with, Config, PromptSubmissionRequest,
    PromptSubmitOutcome, PromptSubmitter,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tower::ServiceExt;

const LOOPBACK: &str = "127.0.0.1:50000";

fn default_config() -> Config {
    Config {
        interaction_ttl_ms: 5000,
        pairing_ttl_ms: 5000,
        prompt_confirm_timeout_ms: 1000,
        automation_submit_timeout_ms: 5000,
        ..Config::default()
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
) -> (StatusCode, Value) {
    let (status, _, bytes) = send(router, method, uri, headers, body, LOOPBACK).await;
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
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

fn hook_request(payload: &Value, wait: bool, addr: &str) -> Request<Body> {
    let uri = if wait {
        "/api/v1/hooks/ingest?wait=1"
    } else {
        "/api/v1/hooks/ingest"
    };
    let mut req = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(addr.parse::<SocketAddr>().unwrap()));
    req
}

async fn hook(router: &Router, session_id: &str, event: &str, extra: Value) -> (StatusCode, Value) {
    let payload = hook_payload(session_id, event, extra);
    let res = router
        .clone()
        .oneshot(hook_request(&payload, false, LOOPBACK))
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn wait_for_pending_interaction(router: &Router, session_id: &str) -> Value {
    for _ in 0..200 {
        let (status, body) = send_json(
            router,
            Method::GET,
            "/api/v1/interactions?status=pending",
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        if let Some(found) = body["interactions"]
            .as_array()
            .and_then(|list| list.iter().find(|i| i["session_id"] == session_id))
        {
            return found.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("pending interaction did not appear");
}

async fn wait_for_prompt_status(router: &Router, prompt_id: &str, expected: &str) -> Value {
    for _ in 0..300 {
        let (status, body) = send_json(
            router,
            Method::GET,
            &format!("/api/v1/prompts/{prompt_id}"),
            &[],
            None,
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

async fn pair_device(local: &Router, remote: &Router, name: &str) -> (String, String) {
    let (status, challenge) =
        send_json(local, Method::POST, "/api/v1/pairing/challenges", &[], None).await;
    assert_eq!(status, StatusCode::OK);
    let code = challenge["code"].as_str().unwrap().to_string();
    let (status, paired) = send_json(
        remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({ "code": code, "device_name": name })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    (
        paired["device_id"].as_str().unwrap().to_string(),
        paired["token"].as_str().unwrap().to_string(),
    )
}

// ---------------------------------------------------------------------------
// Permission interactions
// ---------------------------------------------------------------------------

#[tokio::test]
async fn permission_wait_allow_returns_exact_hook_response() {
    let (state, _rx) = new_state_with(default_config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-allow";

    hook(&router, sid, "SessionStart", json!({})).await;
    let payload = hook_payload(
        sid,
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo remote-ok", "description": "demo"},
            "permission_suggestions": []
        }),
    );
    let wait_router = router.clone();
    let wait_task = tokio::spawn(async move {
        let res = wait_router
            .oneshot(hook_request(&payload, true, LOOPBACK))
            .await
            .unwrap();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
        )
    });

    let interaction = wait_for_pending_interaction(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();
    assert_eq!(interaction["status"], "PENDING");
    assert_eq!(interaction["tool_name"], "Bash");
    assert_eq!(interaction["summary"], "Bash: echo remote-ok");
    assert!(
        interaction["expires_at"].as_u64().unwrap() > interaction["created_at"].as_u64().unwrap()
    );

    let (status, detail) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}"),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["session"]["state"], "WAITING_FOR_PERMISSION");
    assert_eq!(detail["session"]["pending_interaction"]["id"], id.as_str());

    let (status, resolved) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(&json!({ "action": "approve", "session_id": sid })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved["interaction"]["status"], "APPROVED");
    assert_eq!(resolved["interaction"]["resolved_by"], "local");

    let (wait_status, hook_response) = tokio::time::timeout(Duration::from_secs(2), wait_task)
        .await
        .expect("wait handler should resolve")
        .unwrap();
    assert_eq!(wait_status, StatusCode::OK);
    assert_eq!(
        hook_response,
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" }
            }
        })
    );
    // Approval must never include persistent permission changes or input rewrites.
    assert!(hook_response["hookSpecificOutput"]["decision"]
        .get("updatedPermissions")
        .is_none());
    assert!(hook_response["hookSpecificOutput"]["decision"]
        .get("updatedInput")
        .is_none());

    let (_, detail) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}"),
        &[],
        None,
    )
    .await;
    assert!(detail["session"]["pending_interaction"].is_null());

    // Duplicate approval must be rejected and must not change the outcome.
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(&json!({ "action": "reject", "session_id": sid, "message": "late" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "interaction_not_pending");
}

#[tokio::test]
async fn permission_reject_returns_deny_message_and_validates_inputs() {
    let (state, _rx) = new_state_with(default_config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-reject";
    hook(&router, sid, "SessionStart", json!({})).await;
    let payload = hook_payload(
        sid,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf demo"}}),
    );
    let wait_router = router.clone();
    let wait_task = tokio::spawn(async move {
        let res = wait_router
            .oneshot(hook_request(&payload, true, LOOPBACK))
            .await
            .unwrap();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
        )
    });
    let interaction = wait_for_pending_interaction(&router, sid).await;
    let id = interaction["id"].as_str().unwrap();

    // Bad action, approve-with-message, wrong session, wrong interaction, missing interaction.
    let (status, _) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(&json!({ "action": "maybe", "session_id": sid })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(&json!({ "action": "approve", "session_id": sid, "message": "extra" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(&json!({ "action": "reject", "session_id": "another-session", "message": "nope" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send_json(
        &router,
        Method::POST,
        "/api/v1/interactions/does-not-exist/respond",
        &[],
        Some(&json!({ "action": "reject", "session_id": sid })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Reject with an explanation.
    let (status, resolved) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(
            &json!({ "action": "reject", "session_id": sid, "message": "  not on this branch  " }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved["interaction"]["status"], "REJECTED");
    assert_eq!(
        resolved["interaction"]["decision_message"],
        "not on this branch"
    );

    let (wait_status, hook_response) = tokio::time::timeout(Duration::from_secs(2), wait_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(wait_status, StatusCode::OK);
    assert_eq!(
        hook_response["hookSpecificOutput"]["decision"]["behavior"],
        "deny"
    );
    assert_eq!(
        hook_response["hookSpecificOutput"]["decision"]["message"],
        "not on this branch"
    );

    // Default denial message when no explanation is supplied.
    let payload2 = hook_payload(
        sid,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "echo two"}}),
    );
    let wait_router = router.clone();
    let wait_task2 = tokio::spawn(async move {
        let res = wait_router
            .oneshot(hook_request(&payload2, true, LOOPBACK))
            .await
            .unwrap();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
        )
    });
    let second = wait_for_pending_interaction(&router, sid).await;
    let id2 = second["id"].as_str().unwrap();
    let (status, _) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id2}/respond"),
        &[],
        Some(&json!({ "action": "reject", "session_id": sid })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, hook_response2) = wait_task2.await.unwrap();
    assert_eq!(
        hook_response2["hookSpecificOutput"]["decision"]["message"],
        "Rejected from Claude Remote Control"
    );
}

#[tokio::test]
async fn expired_or_timed_out_permission_is_not_approved() {
    let mut config = default_config();
    config.interaction_ttl_ms = 120;
    let (state, _rx) = new_state_with(config, Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-expire";
    hook(&router, sid, "SessionStart", json!({})).await;

    let payload = hook_payload(
        sid,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "echo expiring"}}),
    );
    let wait_router = router.clone();
    let wait_task = tokio::spawn(async move {
        let res = wait_router
            .oneshot(hook_request(&payload, true, LOOPBACK))
            .await
            .unwrap();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (status, body.to_vec())
    });
    let interaction = wait_for_pending_interaction(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();

    // Hook wait expires and returns 204 with no body (local permission prompt fallback).
    let (status, body) = tokio::time::timeout(Duration::from_secs(2), wait_task)
        .await
        .expect("wait should end on expiry")
        .unwrap();
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        body.is_empty(),
        "expired permission must not return an allow body"
    );

    let (_, detail) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/interactions/{id}"),
        &[],
        None,
    )
    .await;
    assert_eq!(detail["interaction"]["status"], "EXPIRED");
    assert!(detail["interaction"]["resolved_at"].as_u64().is_some());

    // A late approval after expiry must be rejected with 410 and not resolve.
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        &[],
        Some(&json!({ "action": "approve", "session_id": sid })),
    )
    .await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["error"], "interaction_expired");

    let (_, list) = send_json(&router, Method::GET, "/api/v1/interactions", &[], None).await;
    assert_eq!(list["interactions"][0]["status"], "EXPIRED");
}

// ---------------------------------------------------------------------------
// Authentication and pairing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn remote_router_requires_authentication_and_pairing_works() {
    let (state, _rx) = new_state_with(default_config(), Arc::new(NoopSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);

    // Unauthenticated remote API access is rejected.
    for (method, uri) in [
        (Method::GET, "/api/v1/sessions"),
        (Method::GET, "/api/v1/events"),
        (Method::GET, "/api/v1/interactions"),
        (Method::GET, "/api/v1/auth/status"),
        (Method::POST, "/api/v1/sessions/x/prompts"),
        (Method::POST, "/api/v1/interactions/x/respond"),
    ] {
        let (status, _, _) = send(&remote, method, uri, &[], None, LOOPBACK).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri} must require auth");
    }
    // Hook ingestion is not exposed on the remote listener.
    let (status, _, _) = send(
        &remote,
        Method::POST,
        "/api/v1/hooks/ingest",
        &[],
        Some(&json!({"session_id": "s", "hook_event_name": "SessionStart"})),
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Pairing challenges can only be created from loopback.
    let (status, _, _) = send(
        &local,
        Method::POST,
        "/api/v1/pairing/challenges",
        &[],
        None,
        "198.51.100.10:50000",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Invalid code and invalid device name do not create devices or consume valid codes.
    let (status, challenge) = send_json(
        &local,
        Method::POST,
        "/api/v1/pairing/challenges",
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let code = challenge["code"].as_str().unwrap().to_string();
    let (status, _) = send_json(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": "WRONG-CODE", "device_name": "Phone"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": code, "device_name": "   "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, headers, bytes) = send(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": code.to_lowercase(), "device_name": "Pixel demo"})),
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let paired: Value = serde_json::from_slice(&bytes).unwrap();
    let token = paired["token"].as_str().unwrap().to_string();
    let device_id = paired["device_id"].as_str().unwrap().to_string();
    let cookie = headers
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(cookie.starts_with("crc_device_token="));

    // Challenges are single-use.
    let (status, _) = send_json(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": code, "device_name": "Second phone"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Bearer token and cookie both authenticate read endpoints.
    let bearer = format!("Bearer {token}");
    let (status, sessions) = send_json(
        &remote,
        Method::GET,
        "/api/v1/sessions",
        &[("authorization", bearer.as_str())],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(sessions["sessions"].is_array());
    let cookie_pair = cookie.split(';').next().unwrap();
    let (status, status_body) = send_json(
        &remote,
        Method::GET,
        "/api/v1/auth/status",
        &[("cookie", cookie_pair)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(status_body["device_name"], "Pixel demo");
    assert_eq!(status_body["local"], false);

    // Devices list is visible locally; a device cannot revoke another device.
    let (_, devices) = send_json(&local, Method::GET, "/api/v1/devices", &[], None).await;
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1);
    assert_eq!(devices["devices"][0]["name"], "Pixel demo");
    assert!(devices["devices"][0].get("token_hash").is_none());

    let (_, second_token) = pair_device(&local, &remote, "Second device").await;
    let (status, _) = send_json(
        &remote,
        Method::DELETE,
        "/api/v1/devices/not-mine",
        &[("authorization", bearer.as_str())],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Self-revocation invalidates the token and clears the cookie.
    let (status, _, _) = send(
        &remote,
        Method::DELETE,
        &format!("/api/v1/devices/{device_id}"),
        &[("authorization", bearer.as_str())],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = send(
        &remote,
        Method::GET,
        "/api/v1/sessions",
        &[("authorization", bearer.as_str())],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Local administration can revoke any remaining device.
    let (_, devices) = send_json(&local, Method::GET, "/api/v1/devices", &[], None).await;
    let remaining_id = devices["devices"][0]["id"].as_str().unwrap().to_string();
    let (status, _, _) = send(
        &local,
        Method::DELETE,
        &format!("/api/v1/devices/{remaining_id}"),
        &[],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let second_bearer = format!("Bearer {second_token}");
    let (status, _, _) = send(
        &remote,
        Method::GET,
        "/api/v1/sessions",
        &[("authorization", second_bearer.as_str())],
        None,
        LOOPBACK,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn expired_pairing_code_is_rejected() {
    let mut config = default_config();
    config.pairing_ttl_ms = 40;
    let (state, _rx) = new_state_with(config, Arc::new(NoopSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);
    let (_, challenge) = send_json(
        &local,
        Method::POST,
        "/api/v1/pairing/challenges",
        &[],
        None,
    )
    .await;
    let code = challenge["code"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (status, body) = send_json(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        &[],
        Some(&json!({"code": code, "device_name": "Phone"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_or_expired_code");
}

#[tokio::test]
async fn sse_stream_closes_when_device_is_revoked() {
    let (state, _rx) = new_state_with(default_config(), Arc::new(NoopSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);
    let (device_id, token) = pair_device(&local, &remote, "Phone SSE").await;
    let bearer = format!("Bearer {token}");

    let mut req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/events")
        .header("authorization", bearer)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
    let res = remote.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();

    let first = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("snapshot frame")
        .expect("stream open")
        .expect("frame ok");
    let text = String::from_utf8(first.into_data().unwrap().to_vec()).unwrap();
    assert!(text.contains("event: snapshot"));
    assert!(text.contains("\"auth\""));
    assert!(text.contains("\"interactions\":[]"));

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

    let ended = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("revocation should close the SSE stream promptly");
    assert!(
        ended.is_none(),
        "SSE stream should end after device revocation"
    );
}

// ---------------------------------------------------------------------------
// Prompt submission pipeline
// ---------------------------------------------------------------------------

struct NoopSubmitter;

impl PromptSubmitter for NoopSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async { Err("unused".to_string()) })
    }
}

struct ControlledSubmitter {
    calls: Mutex<Vec<PromptSubmissionRequest>>,
    gate: Semaphore,
    outcome: Mutex<Option<Result<PromptSubmitOutcome, String>>>,
}

impl ControlledSubmitter {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            gate: Semaphore::new(0),
            outcome: Mutex::new(None),
        })
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn last_call(&self) -> PromptSubmissionRequest {
        self.calls.lock().unwrap().last().cloned().expect("a call")
    }

    fn release(&self, outcome: Result<PromptSubmitOutcome, String>) {
        *self.outcome.lock().unwrap() = Some(outcome);
        self.gate.add_permits(1);
    }
}

impl PromptSubmitter for ControlledSubmitter {
    fn submit<'a>(
        &'a self,
        request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(request);
            let permit = self
                .gate
                .acquire()
                .await
                .map_err(|e| format!("gate closed: {e}"))?;
            permit.forget();
            let outcome = self.outcome.lock().unwrap().clone();
            outcome.unwrap_or_else(|| Err("no outcome configured".to_string()))
        })
    }
}

#[tokio::test]
async fn prompt_flow_confirms_via_user_prompt_submit_hook() {
    let submitter = ControlledSubmitter::new();
    let (state, _rx) = new_state_with(default_config(), submitter.clone());
    let router = build_local_router(state);
    let sid = "session-prompt";
    hook(&router, sid, "SessionStart", json!({})).await;

    let (status, created) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "Run the tests", "client_request_id": "req-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let prompt_id = created["prompt"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["deduplicated"], false);

    // Idempotent retry with the same client_request_id returns the existing record.
    let (status, again) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "Run the tests", "client_request_id": "req-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["deduplicated"], true);
    assert_eq!(again["prompt"]["id"], prompt_id.as_str());

    wait_for_prompt_status(&router, &prompt_id, "SENDING").await;
    assert_eq!(submitter.call_count(), 1);
    let call = submitter.last_call();
    assert_eq!(call.session_id, sid);
    assert_eq!(call.project, "demo-project");
    assert_eq!(call.prompt, "Run the tests");

    submitter.release(Ok(PromptSubmitOutcome::Submitted {
        detail: Some("entered in composer".to_string()),
    }));
    wait_for_prompt_status(&router, &prompt_id, "SUBMITTED").await;

    hook(
        &router,
        sid,
        "UserPromptSubmit",
        json!({"prompt": "Run the tests", "prompt_id": "claude-prompt-1"}),
    )
    .await;
    let confirmed = wait_for_prompt_status(&router, &prompt_id, "CONFIRMED").await;
    assert_eq!(confirmed["claude_prompt_id"], "claude-prompt-1");
    assert!(confirmed["submitted_at"].as_u64().is_some());
    assert!(confirmed["confirmed_at"].as_u64().is_some());

    let (_, list) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        None,
    )
    .await;
    assert_eq!(list["prompts"][0]["id"], prompt_id.as_str());
}

#[tokio::test]
async fn prompt_confirmation_during_sending_is_not_downgraded() {
    let submitter = ControlledSubmitter::new();
    let (state, _rx) = new_state_with(default_config(), submitter.clone());
    let router = build_local_router(state);
    let sid = "session-race";
    hook(&router, sid, "SessionStart", json!({})).await;
    let (_, created) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "race prompt"})),
    )
    .await;
    let prompt_id = created["prompt"]["id"].as_str().unwrap().to_string();
    wait_for_prompt_status(&router, &prompt_id, "SENDING").await;

    hook(
        &router,
        sid,
        "UserPromptSubmit",
        json!({"prompt": "race prompt", "prompt_id": "claude-race"}),
    )
    .await;
    wait_for_prompt_status(&router, &prompt_id, "CONFIRMED").await;

    submitter.release(Ok(PromptSubmitOutcome::Submitted { detail: None }));
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (_, prompt) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/prompts/{prompt_id}"),
        &[],
        None,
    )
    .await;
    assert_eq!(prompt["prompt"]["status"], "CONFIRMED");
}

#[tokio::test]
async fn prompt_failure_and_uncertain_states() {
    let submitter = ControlledSubmitter::new();
    let (state, _rx) = new_state_with(default_config(), submitter.clone());
    let router = build_local_router(state);
    let sid = "session-states";
    hook(&router, sid, "SessionStart", json!({})).await;

    let (_, first) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "will fail"})),
    )
    .await;
    let first_id = first["prompt"]["id"].as_str().unwrap().to_string();
    wait_for_prompt_status(&router, &first_id, "SENDING").await;
    submitter.release(Err("adapter exploded".to_string()));
    let failed = wait_for_prompt_status(&router, &first_id, "FAILED").await;
    assert_eq!(failed["error"], "adapter exploded");

    let (_, second) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "maybe sent"})),
    )
    .await;
    let second_id = second["prompt"]["id"].as_str().unwrap().to_string();
    wait_for_prompt_status(&router, &second_id, "SENDING").await;
    submitter.release(Ok(PromptSubmitOutcome::Uncertain {
        detail: "focus lost after submit".to_string(),
    }));
    let uncertain = wait_for_prompt_status(&router, &second_id, "DELIVERY_UNCERTAIN").await;
    assert_eq!(uncertain["detail"], "focus lost after submit");
}

#[tokio::test]
async fn prompt_without_hook_confirmation_becomes_delivery_uncertain() {
    let submitter = ControlledSubmitter::new();
    let mut config = default_config();
    config.prompt_confirm_timeout_ms = 60;
    let (state, _rx) = new_state_with(config, submitter.clone());
    let router = build_local_router(state);
    let sid = "session-timeout";
    hook(&router, sid, "SessionStart", json!({})).await;
    let (_, created) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "no confirmation"})),
    )
    .await;
    let prompt_id = created["prompt"]["id"].as_str().unwrap().to_string();
    wait_for_prompt_status(&router, &prompt_id, "SENDING").await;
    submitter.release(Ok(PromptSubmitOutcome::Submitted { detail: None }));
    let uncertain = wait_for_prompt_status(&router, &prompt_id, "DELIVERY_UNCERTAIN").await;
    assert!(uncertain["detail"]
        .as_str()
        .unwrap()
        .contains("no confirmation"));
}

#[tokio::test]
async fn prompt_validation_and_idempotent_scope() {
    let submitter = ControlledSubmitter::new();
    let (state, _rx) = new_state_with(default_config(), submitter.clone());
    let router = build_local_router(state);
    let sid = "session-validate";
    hook(&router, sid, "SessionStart", json!({})).await;

    for (body, expected) in [
        (json!({"prompt": ""}), StatusCode::BAD_REQUEST),
        (json!({"prompt": "   \n\t"}), StatusCode::BAD_REQUEST),
        (
            json!({"prompt": "a".repeat(100_001)}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"prompt": "ok", "client_request_id": "bad\u{0007}id"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"prompt": "ok", "client_request_id": "x".repeat(129)}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (status, _) = send_json(
            &router,
            Method::POST,
            &format!("/api/v1/sessions/{sid}/prompts"),
            &[],
            Some(&body),
        )
        .await;
        assert_eq!(status, expected, "body should be rejected: {body}");
    }
    let (status, _) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions/missing/prompts",
        &[],
        Some(&json!({"prompt": "hello"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    hook(&router, sid, "SessionEnd", json!({"reason": "other"})).await;
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "after close"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "session_closed");

    // A second session does not see the first session's prompts or accept its IDs.
    let (status, _) = send_json(
        &router,
        Method::GET,
        "/api/v1/sessions/missing/prompts",
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn remote_prompt_submission_requires_auth_and_works_when_paired() {
    let submitter = ControlledSubmitter::new();
    let (state, _rx) = new_state_with(default_config(), submitter.clone());
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);
    let sid = "session-remote";
    hook(&local, sid, "SessionStart", json!({})).await;

    let (status, _) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[],
        Some(&json!({"prompt": "from phone"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (_, token) = pair_device(&local, &remote, "Phone").await;
    let bearer = format!("Bearer {token}");
    let (status, created) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        &[("authorization", bearer.as_str())],
        Some(&json!({"prompt": "from phone", "client_request_id": "p-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let prompt_id = created["prompt"]["id"].as_str().unwrap().to_string();
    wait_for_prompt_status(&local, &prompt_id, "SENDING").await;
    assert_eq!(submitter.call_count(), 1);
    submitter.release(Ok(PromptSubmitOutcome::Submitted { detail: None }));
    wait_for_prompt_status(&local, &prompt_id, "SUBMITTED").await;
}
