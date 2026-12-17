//! Integration tests for syncing Desktop session names into the backend.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use crc_backend::{
    build_router, new_state, open_persistent_state, refresh_session_titles,
    UnavailablePromptSubmitter,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_dir(name: &str) -> PathBuf {
    let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "crc-session-title-it-{}-{}-{id}",
        std::process::id(),
        name
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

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
    transcript: &Path,
    event: &str,
    extra: Value,
) -> StatusCode {
    let mut payload = json!({
        "session_id": session_id,
        "cwd": r"C:\work\notify-demo",
        "transcript_path": transcript.to_str().unwrap(),
        "hook_event_name": event,
    });
    if let (Some(obj), Some(extra_obj)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in extra_obj {
            obj.insert(k.clone(), v.clone());
        }
    }
    router
        .clone()
        .oneshot(post_hook_request(&payload, "127.0.0.1:50000"))
        .await
        .unwrap()
        .status()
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

fn write_custom_title(dir: &Path, session_id: &str, title: &str) {
    let session_dir = dir.join(session_id);
    std::fs::create_dir_all(&session_dir).unwrap();
    std::fs::write(
        session_dir.join("custom-title.json"),
        json!({ "customTitle": title }).to_string(),
    )
    .unwrap();
}

#[tokio::test]
async fn hook_ingest_uses_desktop_custom_title_and_keeps_it_on_prompts() {
    let dir = temp_dir("first-hook");
    let sid = "11111111-1111-1111-1111-111111111111";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    write_custom_title(&dir, sid, "Desktop session name");

    let (state, _rx) = new_state();
    let router = build_router(state, true);
    assert_eq!(
        send_hook(
            &router,
            sid,
            &transcript,
            "SessionStart",
            json!({"source": "startup"})
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        send_hook(
            &router,
            sid,
            &transcript,
            "UserPromptSubmit",
            json!({"prompt": "A different prompt preview"})
        )
        .await,
        StatusCode::OK
    );

    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["title"], "Desktop session name");
    assert_eq!(detail["session"]["project"], "notify-demo");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn transcript_custom_title_rows_fallback_and_filter_foreign_sessions() {
    let dir = temp_dir("transcript-rows");
    let sid = "22222222-2222-2222-2222-222222222222";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(
        &transcript,
        concat!(
            "{\"type\":\"user\"}\n",
            "{\"type\":\"custom-title\",\"sessionId\":\"foreign-session\",\"customTitle\":\"Wrong parent\"}\n",
            "{\"type\":\"custom-title\",\"sessionId\":\"22222222-2222-2222-2222-222222222222\",\"customTitle\":\"Row name\"}\n",
            "{\"type\":\"custom-title\",\"sessionId\":\"22222222-2222-2222-2222-222222222222\",\"customTitle\":\"Latest row name\"}\n"
        ),
    )
    .unwrap();

    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_hook(&router, sid, &transcript, "SessionStart", json!({})).await;
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["title"], "Latest row name");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn refresh_after_rename_emits_title_event_and_updates_interactions() {
    let dir = temp_dir("rename");
    let sid = "33333333-3333-3333-3333-333333333333";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    write_custom_title(&dir, sid, "Original name");

    let (state, mut rx) = new_state();
    let router = build_router(state.clone(), true);
    send_hook(&router, sid, &transcript, "SessionStart", json!({})).await;
    send_hook(
        &router,
        sid,
        &transcript,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "echo ok"}, "tool_use_id": "call_1"}),
    )
    .await;
    while rx.try_recv().is_ok() {}

    write_custom_title(&dir, sid, "Renamed in Desktop");
    let changed = refresh_session_titles(&state, None).await;
    assert_eq!(changed, vec![sid.to_string()]);
    let (_, sessions) = get_json(&router, "/api/v1/sessions").await;
    assert_eq!(sessions["sessions"][0]["title"], "Renamed in Desktop");

    let mut saw_title_event = false;
    while let Ok(event) = rx.try_recv() {
        if event.kind == "SessionTitleUpdated" && event.session_id == sid {
            assert_eq!(event.summary, "Session name updated");
            assert!(event.detail.is_none());
            saw_title_event = true;
        }
    }
    assert!(saw_title_event, "expected SessionTitleUpdated event");
    assert!(refresh_session_titles(&state, None).await.is_empty());

    let (_, interactions) = get_json(&router, "/api/v1/interactions?status=pending").await;
    assert_eq!(
        interactions["interactions"][0]["session_title"],
        "Renamed in Desktop"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn hook_rename_syncs_pending_interactions_and_emits_title_event() {
    let dir = temp_dir("hook-rename");
    let sid = "66666666-6666-6666-6666-666666666666";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    write_custom_title(&dir, sid, "Original name");

    let (state, mut rx) = new_state();
    let router = build_router(state, true);
    send_hook(&router, sid, &transcript, "SessionStart", json!({})).await;
    send_hook(
        &router,
        sid,
        &transcript,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "echo ok"}, "tool_use_id": "call_1"}),
    )
    .await;
    while rx.try_recv().is_ok() {}

    write_custom_title(&dir, sid, "Renamed before tool hook");
    assert_eq!(
        send_hook(
            &router,
            sid,
            &transcript,
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_use_id": "call_1", "duration_ms": 5, "tool_response": {"stdout": "ok"}})
        )
        .await,
        StatusCode::OK
    );

    let mut saw_title_event = false;
    while let Ok(event) = rx.try_recv() {
        if event.kind == "SessionTitleUpdated" && event.session_id == sid {
            saw_title_event = true;
        }
    }
    assert!(saw_title_event, "expected SessionTitleUpdated event");

    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["title"], "Renamed before tool hook");
    let (_, interactions) = get_json(&router, "/api/v1/interactions?status=pending").await;
    assert_eq!(
        interactions["interactions"][0]["session_title"],
        "Renamed before tool hook"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn rejects_non_local_transcript_paths_in_hooks() {
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    for path in [
        r"\\server\share\x.jsonl",
        r"\\.\pipe\x",
        r"relative\x.jsonl",
    ] {
        let payload = json!({
            "session_id": "77777777-7777-7777-7777-777777777777",
            "cwd": r"C:\work\notify-demo",
            "transcript_path": path,
            "hook_event_name": "SessionStart",
        });
        let res = router
            .clone()
            .oneshot(post_hook_request(&payload, "127.0.0.1:50000"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "path {path}");
    }
}

#[tokio::test]
async fn missing_or_invalid_metadata_keeps_prompt_preview_fallback() {
    let dir = temp_dir("fallback");
    let sid = "44444444-4444-4444-4444-444444444444";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
    let bad_dir = dir.join(sid);
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(bad_dir.join("custom-title.json"), "not json").unwrap();

    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_hook(&router, sid, &transcript, "SessionStart", json!({})).await;
    send_hook(
        &router,
        sid,
        &transcript,
        "UserPromptSubmit",
        json!({"prompt": "Fallback prompt preview"}),
    )
    .await;
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["title"], "Fallback prompt preview");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn desktop_title_persists_across_backend_restart() {
    let dir = temp_dir("persist");
    let sid = "55555555-5555-5555-5555-555555555555";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    write_custom_title(&dir, sid, "Persisted Desktop name");
    let db = dir.join("state.sqlite3");

    let (state, _rx) = open_persistent_state(
        Default::default(),
        Arc::new(UnavailablePromptSubmitter),
        &db,
    )
    .await
    .unwrap();
    let router = build_router(state.clone(), true);
    send_hook(&router, sid, &transcript, "SessionStart", json!({})).await;
    write_custom_title(&dir, sid, "Renamed before restart");
    let changed = refresh_session_titles(&state, None).await;
    assert_eq!(changed, vec![sid.to_string()]);
    drop(router);
    state.close_store().await;

    let _ = std::fs::remove_file(dir.join(sid).join("custom-title.json"));
    let (state, _rx) = open_persistent_state(
        Default::default(),
        Arc::new(UnavailablePromptSubmitter),
        &db,
    )
    .await
    .unwrap();
    let router = build_router(state.clone(), true);
    let (_, detail) = get_json(&router, &format!("/api/v1/sessions/{sid}")).await;
    assert_eq!(detail["session"]["title"], "Renamed before restart");
    drop(router);
    state.close_store().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pending_interaction_title_persists_across_backend_restart() {
    let dir = temp_dir("persist-interaction");
    let sid = "88888888-8888-8888-8888-888888888888";
    let transcript = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&transcript, "").unwrap();
    write_custom_title(&dir, sid, "Original name");
    let db = dir.join("state.sqlite3");

    let (state, _rx) = open_persistent_state(
        Default::default(),
        Arc::new(UnavailablePromptSubmitter),
        &db,
    )
    .await
    .unwrap();
    let router = build_router(state.clone(), true);
    send_hook(&router, sid, &transcript, "SessionStart", json!({})).await;
    send_hook(
        &router,
        sid,
        &transcript,
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {"command": "echo ok"}, "tool_use_id": "call_1"}),
    )
    .await;
    write_custom_title(&dir, sid, "Renamed persistently");
    assert_eq!(
        refresh_session_titles(&state, None).await,
        vec![sid.to_string()]
    );
    drop(router);
    state.close_store().await;

    let (state, _rx) = open_persistent_state(
        Default::default(),
        Arc::new(UnavailablePromptSubmitter),
        &db,
    )
    .await
    .unwrap();
    let router = build_router(state.clone(), true);
    let (_, interactions) = get_json(&router, "/api/v1/interactions?status=all").await;
    assert_eq!(
        interactions["interactions"][0]["session_title"],
        "Renamed persistently"
    );
    drop(router);
    state.close_store().await;
    let _ = std::fs::remove_dir_all(&dir);
}
