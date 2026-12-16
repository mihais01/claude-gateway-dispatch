//! Integration tests for the Step 1 hook ingestion flow.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use crc_backend::{build_router, new_state, Event};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

fn post_hook_request(payload: &Value, source: &str) -> Request<Body> {
    let addr: SocketAddr = source.parse().unwrap();
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/v1/hooks/ingest")
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    req
}

async fn send_hook(
    router: &axum::Router,
    session_id: &str,
    cwd: &str,
    event: &str,
    extra: Value,
) -> StatusCode {
    let mut payload = json!({
        "session_id": session_id,
        "cwd": cwd,
        "transcript_path": "C:\\\\work\\\\demo\\\\transcript.jsonl",
        "hook_event_name": event,
    });
    if let (Some(obj), Some(extra_obj)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in extra_obj {
            obj.insert(k.clone(), v.clone());
        }
    }
    let res = router
        .clone()
        .oneshot(post_hook_request(&payload, "127.0.0.1:50000"))
        .await
        .unwrap();
    res.status()
}

async fn get_json(router: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let res = router
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

#[tokio::test]
async fn health_and_empty_sessions() {
    let (state, _rx) = new_state();
    let router = build_router(state, true);

    let (status, health) = get_json(&router, "/api/v1/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");

    let (status, sessions) = get_json(&router, "/api/v1/sessions").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sessions["sessions"].as_array().unwrap().len(), 0);
    assert_eq!(sessions["cursor"], 0);
}

#[tokio::test]
async fn full_hook_sequence_updates_session_state() {
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    let sid = "11111111-1111-1111-1111-111111111111";
    let cwd = r"C:\work\demo-project";

    assert_eq!(
        send_hook(
            &router,
            sid,
            cwd,
            "SessionStart",
            json!({"source": "startup"})
        )
        .await,
        StatusCode::OK
    );
    let (_, sessions) = get_json(&router, "/api/v1/sessions").await;
    let session = &sessions["sessions"][0];
    assert_eq!(session["state"], "IDLE");
    assert_eq!(session["project"], "demo-project");

    assert_eq!(
        send_hook(
            &router,
            sid,
            cwd,
            "UserPromptSubmit",
            json!({"prompt": "Run echo ok"})
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        send_hook(
            &router,
            sid,
            cwd,
            "PreToolUse",
            json!({"tool_name": "Bash", "tool_input": {"command": "echo ok"}, "tool_use_id": "call_1"})
        )
        .await,
        StatusCode::OK
    );
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["state"], "RUNNING");
    assert_eq!(detail["session"]["current_tool"], "Bash");
    assert_eq!(detail["session"]["title"], "Run echo ok");

    assert_eq!(
        send_hook(
            &router,
            sid,
            cwd,
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_use_id": "call_1", "duration_ms": 42, "tool_response": {"stdout": "ok"}})
        )
        .await,
        StatusCode::OK
    );

    assert_eq!(
        send_hook(
            &router,
            sid,
            cwd,
            "PermissionRequest",
            json!({"tool_name": "Bash", "tool_input": {"command": "echo ok"}, "tool_use_id": "call_2"})
        )
        .await,
        StatusCode::OK
    );
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["state"], "WAITING_FOR_PERMISSION");
    assert_eq!(
        detail["session"]["pending_interaction"]["kind"],
        "permission"
    );
    assert_eq!(
        detail["session"]["pending_interaction"]["summary"],
        "Bash: echo ok"
    );

    assert_eq!(
        send_hook(
            &router,
            sid,
            cwd,
            "Stop",
            json!({"last_assistant_message": "done"})
        )
        .await,
        StatusCode::OK
    );
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["state"], "COMPLETED");
    assert_eq!(detail["session"]["last_assistant"], "done");
    assert!(detail["session"]["pending_interaction"].is_null());
    assert!(detail["session"].get("transcript_path").is_none());

    assert_eq!(
        send_hook(&router, sid, cwd, "SessionEnd", json!({"reason": "other"})).await,
        StatusCode::OK
    );
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["state"], "CLOSED");
}

#[tokio::test]
async fn two_concurrent_sessions_in_same_repo_stay_distinct() {
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    let cwd = r"C:\work\same-repo";
    let a = "aaaaaaaa-0000-0000-0000-000000000001";
    let b = "bbbbbbbb-0000-0000-0000-000000000002";

    send_hook(&router, a, cwd, "SessionStart", json!({})).await;
    send_hook(&router, b, cwd, "SessionStart", json!({})).await;
    send_hook(
        &router,
        a,
        cwd,
        "UserPromptSubmit",
        json!({"prompt": "prompt A"}),
    )
    .await;
    send_hook(
        &router,
        b,
        cwd,
        "UserPromptSubmit",
        json!({"prompt": "prompt B"}),
    )
    .await;
    send_hook(
        &router,
        a,
        cwd,
        "Stop",
        json!({"last_assistant_message": "reply A"}),
    )
    .await;
    send_hook(
        &router,
        b,
        cwd,
        "Stop",
        json!({"last_assistant_message": "reply B"}),
    )
    .await;

    let (_, sessions) = get_json(&router, "/api/v1/sessions").await;
    let list = sessions["sessions"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    let map: std::collections::HashMap<String, Value> = list
        .iter()
        .map(|s| (s["id"].as_str().unwrap().to_string(), s.clone()))
        .collect();
    assert_eq!(map[a]["title"], "prompt A");
    assert_eq!(map[a]["last_assistant"], "reply A");
    assert_eq!(map[b]["title"], "prompt B");
    assert_eq!(map[b]["last_assistant"], "reply B");
}

#[tokio::test]
async fn rejects_invalid_and_non_loopback_ingest() {
    let (state, _rx) = new_state();
    let router = build_router(state, true);

    let bad = json!({"cwd": "C:\\\\work\\\\demo", "hook_event_name": "SessionStart"});
    let res = router
        .clone()
        .oneshot(post_hook_request(&bad, "127.0.0.1:50000"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let good = json!({"session_id": "s1", "hook_event_name": "SessionStart"});
    let res = router
        .clone()
        .oneshot(post_hook_request(&good, "192.168.1.50:50000"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // The remote-facing router must not expose hook ingestion at all.
    let (remote_state, _rx2) = new_state();
    let remote_router = build_router(remote_state, false);
    let res = remote_router
        .oneshot(post_hook_request(&good, "127.0.0.1:50000"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn sse_snapshot_contains_sessions_and_events() {
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_hook(
        &router,
        "s-sse",
        r"C:\work\sse-demo",
        "SessionStart",
        json!({}),
    )
    .await;

    let res = router
        .oneshot(Request::get("/api/v1/events").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));

    let mut body = res.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.frame())
        .await
        .expect("snapshot frame should arrive promptly")
        .expect("stream should yield a frame")
        .expect("frame should be ok");
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.contains("event: snapshot"), "unexpected frame: {text}");
    assert!(text.contains("s-sse"));
    assert!(text.contains("SessionStarted"));
}

#[tokio::test]
async fn event_sequence_increases_and_broadcasts() {
    let (state, mut rx) = new_state();
    let router = build_router(state, true);
    send_hook(&router, "s1", r"C:\work\x", "SessionStart", json!({})).await;
    send_hook(
        &router,
        "s1",
        r"C:\work\x",
        "UserPromptSubmit",
        json!({"prompt": "hi"}),
    )
    .await;

    let first: Event = rx.recv().await.unwrap();
    let second: Event = rx.recv().await.unwrap();
    assert_eq!(first.seq, 1);
    assert_eq!(first.kind, "SessionStarted");
    assert_eq!(second.seq, 2);
    assert_eq!(second.kind, "PromptSubmitted");
}
