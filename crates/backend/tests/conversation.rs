//! Integration tests for the read-only conversation transcript endpoint.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use crc_backend::{build_router, new_state};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tower::ServiceExt;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_dir(name: &str) -> PathBuf {
    let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "crc-conversation-it-{}-{}-{id}",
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

async fn send_session_start(router: &axum::Router, session_id: &str, transcript: &Path) {
    let payload = json!({
        "session_id": session_id,
        "cwd": r"C:\work\conversation-demo",
        "transcript_path": transcript.to_str().unwrap(),
        "hook_event_name": "SessionStart",
        "source": "startup",
    });
    let status = router
        .clone()
        .oneshot(post_hook_request(&payload, "127.0.0.1:50000"))
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::OK);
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

fn write_transcript(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
}

fn append_line(path: &Path, line: &Value) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(file, "{line}").unwrap();
}

const SID: &str = "11111111-2222-3333-4444-555555555555";

#[tokio::test]
async fn filters_and_normalizes_conversation_rows() {
    let dir = temp_dir("filters");
    let transcript = dir.join("session.jsonl");
    let mut content = String::new();
    for row in [
        json!({"type":"custom-title","sessionId":SID,"customTitle":"Synthetic"}),
        json!({"type":"user","sessionId":"other-session","uuid":"u-foreign","message":{"role":"user","content":"Foreign"}}),
        json!({"type":"user","sessionId":SID,"isSidechain":true,"uuid":"u-side","message":{"role":"user","content":"Sidechain"}}),
        json!({"type":"user","sessionId":SID,"agentId":"agent-1","uuid":"u-agent","message":{"role":"user","content":"Agent"}}),
        json!({"type":"user","sessionId":SID,"isMeta":true,"uuid":"u-meta","message":{"role":"user","content":"Meta"}}),
        json!({"type":"user","sessionId":SID,"promptSource":"system","uuid":"u-sys","message":{"role":"user","content":"System"}}),
        json!({"type":"attachment","sessionId":SID,"uuid":"att","content":"injected"}),
        json!({"type":"user","sessionId":SID,"uuid":"u1","timestamp":"2026-12-17T10:00:00.000Z","message":{"role":"user","content":[{"type":"text","text":"Hello Claude"}]}}),
        json!({"type":"user","sessionId":SID,"uuid":"u2","timestamp":"2026-12-17T10:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"Look at this"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"BASE64DATA"}}]}}),
        json!({"type":"assistant","sessionId":SID,"uuid":"a1","timestamp":"2026-12-17T10:00:02.000Z","message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"secret thought","signature":"sig-value"},{"type":"text","text":"Let me check."}]}}),
        json!({"type":"assistant","sessionId":SID,"uuid":"a2","timestamp":"2026-12-17T10:00:03.000Z","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"call_1","name":"Bash","input":{"command":"echo ok"}}]}}),
        json!({"type":"user","sessionId":SID,"uuid":"tr1","timestamp":"2026-12-17T10:00:04.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1","is_error":false,"content":[{"type":"text","text":"ok"},{"type":"image","source":{"type":"base64","data":"IMG"}}]}]}}),
        json!({"type":"assistant","sessionId":SID,"isApiErrorMessage":true,"uuid":"aerr","message":{"id":"m-err","role":"assistant","content":[{"type":"text","text":"API error"}]}}),
        json!({"type":"assistant","sessionId":SID,"uuid":"a3","timestamp":"2026-12-17T10:00:05.000Z","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"Done"},{"type":"tool_use","id":"call_2","name":"Write","input":{"content":"a".repeat(9000)}}]}}),
    ] {
        content.push_str(&row.to_string());
        content.push('\n');
    }
    content.push_str("{\"type\":\"user\",\"uuid\":\"partial\",\"message\":{\"role\":\"user\",\"content\":\"Partial");
    write_transcript(&transcript, &content);

    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_session_start(&router, SID, &transcript).await;

    let (status, page) = get_json(&router, &format!("/api/v1/sessions/{SID}/conversation")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["session_id"], SID);
    assert_eq!(page["available"], true);
    assert_eq!(page["has_more"], false);
    let items = page["items"].as_array().unwrap();
    let kinds: Vec<&str> = items
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "user_message",
            "user_message",
            "assistant_message",
            "tool_result",
            "assistant_message"
        ]
    );

    assert_eq!(items[0]["id"], "user:u1");
    assert_eq!(items[0]["ts_ms"], 1_797_501_600_000u64);
    assert_eq!(items[0]["blocks"][0]["type"], "text");
    assert_eq!(items[0]["blocks"][0]["text"], "Hello Claude");
    assert_eq!(items[0]["blocks"][0]["truncated"], false);
    assert_eq!(items[1]["blocks"][1]["type"], "image");
    assert_eq!(items[1]["blocks"][1]["media_type"], "image/png");

    assert_eq!(items[2]["id"], "assistant:m1");
    assert_eq!(items[2]["message_id"], "m1");
    let blocks = items[2]["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0]["type"], "thinking");
    assert_eq!(blocks[0]["text"], "secret thought");
    assert_eq!(blocks[0]["truncated"], false);
    assert_eq!(blocks[1]["type"], "text");
    assert_eq!(blocks[1]["text"], "Let me check.");
    assert_eq!(blocks[2]["type"], "tool_use");
    assert_eq!(blocks[2]["name"], "Bash");
    assert_eq!(blocks[2]["input"]["command"], "echo ok");

    assert_eq!(items[3]["tool_use_id"], "call_1");
    assert_eq!(items[3]["content"], "ok");
    assert_eq!(items[3]["is_error"], false);
    assert_eq!(items[3]["image_count"], 1);
    assert_eq!(items[3]["truncated"], false);

    assert_eq!(items[4]["id"], "assistant:m2");
    assert_eq!(items[4]["blocks"][1]["input"]["truncated"], true);
    let body = page.to_string();
    for forbidden in [
        "BASE64DATA",
        "IMG",
        "sig-value",
        "Foreign",
        "Sidechain",
        "Agent",
        "Meta",
        "System",
        "API error",
        "Partial",
        "injected",
        "transcript_path",
        "custom-title",
    ] {
        assert!(!body.contains(forbidden), "response leaked {forbidden}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn latest_and_older_pages_keep_assistant_groups_whole() {
    let dir = temp_dir("pages");
    let transcript = dir.join("session.jsonl");
    let rows = [
        json!({"type":"user","sessionId":SID,"uuid":"u1","timestamp":"2026-12-17T10:00:00Z","message":{"role":"user","content":"First"}}),
        json!({"type":"assistant","sessionId":SID,"uuid":"a1","timestamp":"2026-12-17T10:00:01Z","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"Reply one"}]}}),
        json!({"type":"user","sessionId":SID,"uuid":"u2","timestamp":"2026-12-17T10:00:02Z","message":{"role":"user","content":"Second"}}),
        json!({"type":"assistant","sessionId":SID,"uuid":"a2","timestamp":"2026-12-17T10:00:03Z","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"Reply two"}]}}),
    ];
    let mut content = String::new();
    for row in &rows {
        content.push_str(&row.to_string());
        content.push('\n');
    }
    write_transcript(&transcript, &content);

    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_session_start(&router, SID, &transcript).await;

    let (status, page) = get_json(
        &router,
        &format!("/api/v1/sessions/{SID}/conversation?limit=2"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "user:u2");
    assert_eq!(items[1]["id"], "assistant:m2");
    assert_eq!(page["has_more"], true);
    let before = page["before_cursor"].as_str().unwrap().to_string();
    let after = page["after_cursor"].as_str().unwrap().to_string();

    let (status, older) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?limit=1&before={}",
            url_encode(&before)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let older_items = older["items"].as_array().unwrap();
    assert_eq!(older_items.len(), 1);
    assert_eq!(older_items[0]["id"], "assistant:m1");
    assert_eq!(older["has_more"], true);

    let before2 = older["before_cursor"].as_str().unwrap().to_string();
    let (_, first) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?limit=1&before={}",
            url_encode(&before2)
        ),
    )
    .await;
    assert_eq!(first["items"].as_array().unwrap()[0]["id"], "user:u1");
    assert_eq!(first["has_more"], false);

    let (_, empty_delta) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?after={}",
            url_encode(&after)
        ),
    )
    .await;
    assert_eq!(empty_delta["items"].as_array().unwrap().len(), 0);
    assert_eq!(empty_delta["has_more"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn after_delta_reemits_assistant_message_when_rows_continue() {
    let dir = temp_dir("delta");
    let transcript = dir.join("session.jsonl");
    std::fs::write(
        &transcript,
        format!(
            "{}\n{}\n",
            json!({"type":"user","sessionId":SID,"uuid":"u1","timestamp":"2026-12-17T10:00:00Z","message":{"role":"user","content":"Run it"}}),
            json!({"type":"assistant","sessionId":SID,"uuid":"a1","timestamp":"2026-12-17T10:00:01Z","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"Checking"}]}})
        ),
    )
    .unwrap();
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_session_start(&router, SID, &transcript).await;

    let (_, latest) = get_json(&router, &format!("/api/v1/sessions/{SID}/conversation")).await;
    let after = latest["after_cursor"].as_str().unwrap().to_string();
    assert_eq!(latest["items"].as_array().unwrap().len(), 2);

    append_line(
        &transcript,
        &json!({"type":"assistant","sessionId":SID,"uuid":"a2","timestamp":"2026-12-17T10:00:02Z","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"call_1","name":"Bash","input":{"command":"pwd"}}]}}),
    );
    let (status, delta) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?after={}",
            url_encode(&after)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = delta["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "assistant:m1");
    assert_eq!(items[0]["blocks"].as_array().unwrap().len(), 2);
    assert_eq!(items[0]["blocks"][1]["type"], "tool_use");
    let after2 = delta["after_cursor"].as_str().unwrap().to_string();

    append_line(
        &transcript,
        &json!({"type":"user","sessionId":SID,"uuid":"u2","timestamp":"2026-12-17T10:00:03Z","message":{"role":"user","content":"Next"}}),
    );
    let (_, delta2) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?after={}",
            url_encode(&after2)
        ),
    )
    .await;
    let items2 = delta2["items"].as_array().unwrap();
    assert_eq!(items2.len(), 1);
    assert_eq!(items2[0]["id"], "user:u2");
    assert_eq!(items2[0]["blocks"][0]["text"], "Next");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn rejects_invalid_stale_and_conflicting_cursors() {
    let dir = temp_dir("cursors");
    let transcript = dir.join("session.jsonl");
    write_transcript(
        &transcript,
        &format!(
            "{}\n",
            json!({"type":"user","sessionId":SID,"uuid":"u1","message":{"role":"user","content":"Hello"}})
        ),
    );
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_session_start(&router, SID, &transcript).await;

    let (_, latest) = get_json(&router, &format!("/api/v1/sessions/{SID}/conversation")).await;
    let after = latest["after_cursor"].as_str().unwrap().to_string();
    let before = latest["before_cursor"].as_str();

    let (status, _) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?before={}&after={}",
            url_encode(&after),
            url_encode(&after)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = get_json(
        &router,
        &format!("/api/v1/sessions/{SID}/conversation?after=not-a-cursor"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_cursor");

    let (status, body) = get_json(
        &router,
        &format!("/api/v1/sessions/{SID}/conversation?before=not-a-cursor"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_cursor");

    write_transcript(
        &transcript,
        &format!(
            "{}\n{}\n",
            json!({"type":"user","sessionId":SID,"uuid":"u1","message":{"role":"user","content":"Replaced"}}),
            json!({"type":"user","sessionId":SID,"uuid":"u2","message":{"role":"user","content":"New"}})
        ),
    );
    let (status, body) = get_json(
        &router,
        &format!(
            "/api/v1/sessions/{SID}/conversation?after={}",
            url_encode(&after)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "cursor_stale");
    let _ = before;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn missing_paths_unknown_sessions_and_remote_auth() {
    let dir = temp_dir("missing");
    let sid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let missing = dir.join("does-not-exist.jsonl");
    let (state, _rx) = new_state();
    let local = build_router(state.clone(), true);
    send_session_start(&local, sid, &missing).await;
    let (status, page) = get_json(&local, &format!("/api/v1/sessions/{sid}/conversation")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["available"], false);
    assert_eq!(page["items"].as_array().unwrap().len(), 0);
    assert!(page["before_cursor"].is_null());
    assert!(page["after_cursor"].is_null());

    let (status, _) = get_json(&local, "/api/v1/sessions/unknown/conversation").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let remote = build_router(state, false);
    let (status, _) = get_json(&remote, &format!("/api/v1/sessions/{sid}/conversation")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn empty_and_metadata_only_transcripts_are_available_without_items() {
    let dir = temp_dir("empty");
    let sid = "99999999-8888-7777-6666-555555555555";
    let transcript = dir.join("empty.jsonl");
    write_transcript(
        &transcript,
        &format!(
            "{}\n",
            json!({"type":"custom-title","sessionId":sid,"customTitle":"Name"})
        ),
    );
    let (state, _rx) = new_state();
    let router = build_router(state, true);
    send_session_start(&router, sid, &transcript).await;

    let (status, page) = get_json(&router, &format!("/api/v1/sessions/{sid}/conversation")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["available"], true);
    assert_eq!(page["items"].as_array().unwrap().len(), 0);
    assert!(page["after_cursor"].is_string());
    let _ = std::fs::remove_dir_all(&dir);
}

fn url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
