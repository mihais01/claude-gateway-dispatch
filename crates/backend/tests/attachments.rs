//! Integration tests for phone attachment uploads and conversation media serving.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::Router;
use base64::Engine;
use crc_backend::{
    build_local_router, build_remote_router, cleanup_expired_attachments, new_state_with,
    open_persistent_state, Config, PromptSubmissionRequest, PromptSubmitOutcome, PromptSubmitter,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

const SID: &str = "11111111-2222-3333-4444-555555555555";
const SID2: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const LOOPBACK: &str = "127.0.0.1:50000";

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_dir(name: &str) -> PathBuf {
    let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "crc-attachments-it-{}-{}-{id}",
        std::process::id(),
        name
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn temp_db_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("crc-attachments-tests");
    let _ = std::fs::create_dir_all(&dir);
    let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
    let path = dir.join(format!("{name}-{}-{id}.sqlite3", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    path
}

fn cleanup_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

struct RecordingSubmitter {
    requests: Mutex<Vec<PromptSubmissionRequest>>,
}

impl RecordingSubmitter {
    fn new() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
        }
    }

    fn prompts(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|request| request.prompt.clone())
            .collect()
    }
}

impl PromptSubmitter for RecordingSubmitter {
    fn submit<'a>(
        &'a self,
        request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>>
    {
        self.requests.lock().unwrap().push(request);
        Box::pin(async {
            Ok(PromptSubmitOutcome::Submitted {
                detail: Some("recorded".to_string()),
            })
        })
    }
}

struct ImmediateSubmitter;

impl PromptSubmitter for ImmediateSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>>
    {
        Box::pin(async {
            Ok(PromptSubmitOutcome::Submitted {
                detail: Some("ok".to_string()),
            })
        })
    }
}

async fn request(
    router: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    content_type: Option<&str>,
    body: Body,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    if let Some(content_type) = content_type {
        builder = builder.header("content-type", content_type);
    }
    let mut req = builder.body(body).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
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
    token: Option<&str>,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let (status, _headers, bytes) = request(
        router,
        method,
        uri,
        token,
        body.map(|_| "application/json"),
        body.map(|value| Body::from(value.to_string()))
            .unwrap_or_else(Body::empty),
    )
    .await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn send_session_start(router: &Router, session_id: &str, transcript: &Path) {
    let payload = json!({
        "session_id": session_id,
        "cwd": r"C:\work\attachments-demo",
        "transcript_path": transcript.to_str().unwrap(),
        "hook_event_name": "SessionStart",
        "source": "startup",
    });
    let (status, _) = send_json(
        router,
        Method::POST,
        "/api/v1/hooks/ingest",
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

async fn send_hook(router: &Router, payload: &Value) -> StatusCode {
    let (status, _) = send_json(
        router,
        Method::POST,
        "/api/v1/hooks/ingest",
        None,
        Some(payload),
    )
    .await;
    status
}

async fn pair_remote(local: &Router, remote: &Router) -> String {
    let (status, challenge) = send_json(
        local,
        Method::POST,
        "/api/v1/pairing/challenges",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let code = challenge["code"].as_str().unwrap().to_string();
    let (status, paired) = send_json(
        remote,
        Method::POST,
        "/api/v1/pair/complete",
        None,
        Some(&json!({"code": code, "device_name": "Attachment phone"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    paired["token"].as_str().unwrap().to_string()
}

fn png_bytes() -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x01, 0x02, 0x03, 0x04,
    ]
}

async fn upload(
    router: &Router,
    token: Option<&str>,
    session_id: &str,
    query: &str,
    content_type: &str,
    bytes: Vec<u8>,
) -> (StatusCode, Value) {
    let uri = format!("/api/v1/sessions/{session_id}/attachments?filename={query}");
    let (status, _headers, body) = request(
        router,
        Method::POST,
        &uri,
        token,
        Some(content_type),
        Body::from(bytes),
    )
    .await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn wait_prompt(router: &Router, token: Option<&str>, prompt_id: &str, status: &str) -> Value {
    for _ in 0..300 {
        let (code, body) = send_json(
            router,
            Method::GET,
            &format!("/api/v1/prompts/{prompt_id}"),
            token,
            None,
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        if body["prompt"]["status"] == status {
            return body["prompt"].clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("prompt did not reach {status}");
}

#[tokio::test]
async fn upload_prompt_manifest_download_and_session_scoping() {
    let root = temp_dir("upload");
    let uploads = root.join("uploads");
    let transcript = root.join("session.jsonl");
    std::fs::write(&transcript, "").unwrap();
    let cfg = Config {
        uploads_dir: Some(uploads.clone()),
        ..Config::default()
    };
    let recorder = Arc::new(RecordingSubmitter::new());
    let submitter: Arc<dyn PromptSubmitter> = recorder.clone();
    let (state, _rx) = new_state_with(cfg, submitter);
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);
    send_session_start(&local, SID, &transcript).await;
    let token = pair_remote(&local, &remote).await;

    let no_auth = upload(
        &remote,
        None,
        SID,
        "notes.txt",
        "text/plain",
        b"hello".to_vec(),
    )
    .await;
    assert_eq!(no_auth.0, StatusCode::UNAUTHORIZED);

    let text = b"hello attachment".to_vec();
    let (status, uploaded) = upload(
        &remote,
        Some(&token),
        SID,
        "..%5C..%5Cnotes%5Creport.txt",
        "text/plain",
        text.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let info = &uploaded["attachment"];
    let text_id = info["id"].as_str().unwrap().to_string();
    assert_eq!(info["session_id"], SID);
    assert_eq!(info["filename"], "report.txt");
    assert_eq!(info["media_type"], "text/plain; charset=utf-8");
    assert_eq!(info["size_bytes"], text.len() as u64);
    let sha = info["sha256"].as_str().unwrap();
    assert_eq!(sha.len(), 64);
    assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(info["expires_at"].as_u64().unwrap() > info["created_at"].as_u64().unwrap());

    let uri = format!("/api/v1/sessions/{SID}/attachments/{text_id}");
    let (status, headers, body) = request(
        &remote,
        Method::GET,
        &uri,
        Some(&token),
        None,
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, text);
    assert_eq!(headers["content-type"], "application/octet-stream");
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"report.txt\"; filename*=UTF-8''report.txt"
    );
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(
        headers["content-security-policy"],
        "default-src 'none'; sandbox"
    );
    assert_eq!(headers["cache-control"], "private, no-store");
    assert_eq!(headers["x-attachment-name"], "report.txt");

    let (status, _) = send_json(&remote, Method::GET, &uri, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, wrong_session) = send_json(
        &remote,
        Method::GET,
        &format!("/api/v1/sessions/other-session/attachments/{text_id}"),
        Some(&token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(wrong_session["error"], "attachment_not_found");

    let (status, missing_session) = upload(
        &remote,
        Some(&token),
        "other-session",
        "a.txt",
        "text/plain",
        b"x".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing_session["error"], "session_not_found");

    let (status, empty) = upload(
        &remote,
        Some(&token),
        SID,
        "empty.txt",
        "text/plain",
        Vec::new(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(empty["error"], "invalid_attachment");

    let png = png_bytes();
    let (status, uploaded_image) = upload(
        &remote,
        Some(&token),
        SID,
        "photo.png",
        "image/png",
        png.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let image_id = uploaded_image["attachment"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(uploaded_image["attachment"]["media_type"], "image/png");

    let (status, headers, body) = request(
        &remote,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/attachments/{image_id}"),
        Some(&token),
        None,
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, png);
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(
        headers["content-disposition"],
        "inline; filename=\"photo.png\"; filename*=UTF-8''photo.png"
    );

    let oversized = vec![0u8; 25 * 1024 * 1024 + 1];
    let (status, too_large) = upload(
        &remote,
        Some(&token),
        SID,
        "big.bin",
        "application/octet-stream",
        oversized,
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(too_large["error"], "attachment_too_large");

    let (status, prompt_response) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{SID}/prompts"),
        Some(&token),
        Some(&json!({
            "prompt": "Please review",
            "client_request_id": "att-prompt-1",
            "attachment_ids": [text_id, image_id],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let prompt = &prompt_response["prompt"];
    let prompt_id = prompt["id"].as_str().unwrap().to_string();
    let final_prompt = prompt["prompt"].as_str().unwrap().to_string();
    assert!(
        final_prompt.starts_with("Please review\n\nAttached files (local workstation paths):\n")
    );
    assert!(final_prompt.contains(&format!(
        "- report.txt (text/plain; charset=utf-8, {} bytes): ",
        text.len()
    )));
    assert!(final_prompt.contains(&format!("- photo.png (image/png, {} bytes): ", png.len())));
    let uploads_abs = std::path::absolute(&uploads).unwrap();
    assert!(final_prompt.contains(&uploads_abs.to_string_lossy().to_string()));
    assert!(final_prompt.contains(&text_id));
    assert!(final_prompt.contains(&image_id));
    assert_eq!(prompt["attachments"].as_array().unwrap().len(), 2);
    assert_eq!(prompt["attachments"][0]["filename"], "report.txt");
    assert_eq!(prompt["attachments"][1]["media_type"], "image/png");

    for _ in 0..100 {
        if !recorder.prompts().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(recorder.prompts(), vec![final_prompt.clone()]);
    let submitted = wait_prompt(&remote, Some(&token), &prompt_id, "SUBMITTED").await;
    assert_eq!(submitted["attachments"].as_array().unwrap().len(), 2);
    assert_eq!(submitted["prompt"], final_prompt);

    // Desktop hook text may use CRLF line endings; confirmation still matches.
    let hook_status = send_hook(
        &local,
        &json!({
            "session_id": SID,
            "cwd": r"C:\work\attachments-demo",
            "transcript_path": transcript.to_str().unwrap(),
            "hook_event_name": "UserPromptSubmit",
            "prompt": final_prompt.replace('\n', "\r\n"),
            "prompt_id": "hook-att-1",
        }),
    )
    .await;
    assert_eq!(hook_status, StatusCode::OK);
    let confirmed = wait_prompt(&remote, Some(&token), &prompt_id, "CONFIRMED").await;
    assert_eq!(confirmed["attachments"].as_array().unwrap().len(), 2);

    let (status, attachment_only) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{SID}/prompts"),
        Some(&token),
        Some(&json!({
            "prompt": "",
            "client_request_id": "att-prompt-2",
            "attachment_ids": [image_id],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(attachment_only["prompt"]["prompt"]
        .as_str()
        .unwrap()
        .starts_with(
            "Please inspect the attached file(s).\n\nAttached files (local workstation paths):\n"
        ));
    assert_eq!(
        attachment_only["prompt"]["attachments"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (status, duplicate) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{SID}/prompts"),
        Some(&token),
        Some(&json!({
            "prompt": "Once",
            "client_request_id": "att-prompt-3",
            "attachment_ids": [image_id, image_id],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(
        duplicate["prompt"]["attachments"].as_array().unwrap().len(),
        1
    );

    let (status, too_many) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{SID}/prompts"),
        Some(&token),
        Some(&json!({
            "prompt": "Too many",
            "client_request_id": "att-prompt-4",
            "attachment_ids": [image_id, image_id, image_id, image_id, image_id, image_id],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(too_many["error"], "invalid_attachment");

    let (status, missing) = send_json(
        &remote,
        Method::POST,
        &format!("/api/v1/sessions/{SID}/prompts"),
        Some(&token),
        Some(&json!({
            "prompt": "Missing",
            "client_request_id": "att-prompt-5",
            "attachment_ids": ["does-not-exist"],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["error"], "attachment_not_found");

    let end_status = send_hook(
        &local,
        &json!({
            "session_id": SID,
            "cwd": r"C:\work\attachments-demo",
            "hook_event_name": "SessionEnd",
            "transcript_path": transcript.to_str().unwrap(),
        }),
    )
    .await;
    assert_eq!(end_status, StatusCode::OK);
    let (status, closed) = upload(
        &remote,
        Some(&token),
        SID,
        "late.txt",
        "text/plain",
        b"late".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(closed["error"], "session_closed");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn attachments_persist_across_restart_and_cleanup_is_scoped() {
    let root = temp_dir("persist");
    let uploads = root.join("uploads");
    let transcript = root.join("session.jsonl");
    std::fs::write(&transcript, "").unwrap();
    let db = temp_db_path("attachments");
    let cfg = Config {
        uploads_dir: Some(uploads.clone()),
        ..Config::default()
    };
    let (state1, _rx1) = open_persistent_state(cfg.clone(), Arc::new(ImmediateSubmitter), &db)
        .await
        .unwrap();
    let local1 = build_local_router(state1.clone());
    send_session_start(&local1, SID, &transcript).await;

    let (status, uploaded) = upload(
        &local1,
        None,
        SID,
        "persist.txt",
        "text/plain",
        b"persisted attachment".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let attachment_id = uploaded["attachment"]["id"].as_str().unwrap().to_string();
    let (status, queued) = send_json(
        &local1,
        Method::POST,
        &format!("/api/v1/sessions/{SID}/prompts"),
        None,
        Some(&json!({
            "prompt": "Remember",
            "client_request_id": "persist-1",
            "attachment_ids": [attachment_id],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let prompt_id = queued["prompt"]["id"].as_str().unwrap().to_string();
    wait_prompt(&local1, None, &prompt_id, "SUBMITTED").await;

    drop(local1);
    drop(state1);

    let (state2, _rx2) = open_persistent_state(cfg, Arc::new(ImmediateSubmitter), &db)
        .await
        .unwrap();
    let local2 = build_local_router(state2.clone());
    let (status, body) = send_json(
        &local2,
        Method::GET,
        &format!("/api/v1/prompts/{prompt_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["prompt"]["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(body["prompt"]["attachments"][0]["id"], attachment_id);
    assert_eq!(body["prompt"]["attachments"][0]["filename"], "persist.txt");
    assert!(body["prompt"]["prompt"]
        .as_str()
        .unwrap()
        .contains("Attached files (local workstation paths):"));

    // A copied sidecar whose internal id does not match its filename is rejected.
    let sidecar = uploads.join(format!("{attachment_id}.json"));
    let copied = uploads.join("copied.json");
    std::fs::copy(&sidecar, &copied).unwrap();
    let (status, copied_body) = send_json(
        &local2,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/attachments/copied"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(copied_body["error"], "attachment_not_found");
    let _ = std::fs::remove_file(&copied);

    // Expired attachments are removed; a crafted sidecar cannot escape the root.
    let mut meta: Value =
        serde_json::from_str(&std::fs::read_to_string(&sidecar).unwrap()).unwrap();
    meta["expires_at"] = json!(1);
    std::fs::write(&sidecar, serde_json::to_vec(&meta).unwrap()).unwrap();
    let outside = uploads.join("outside.txt");
    std::fs::write(&outside, b"keep me").unwrap();
    let evil = uploads.join("evil.json");
    std::fs::write(
        &evil,
        serde_json::to_vec(&json!({
            "id": "../outside.txt",
            "session_id": SID,
            "filename": "evil.txt",
            "media_type": "text/plain",
            "size_bytes": 7,
            "sha256": "x",
            "created_at": 1,
            "expires_at": 1,
        }))
        .unwrap(),
    )
    .unwrap();
    cleanup_expired_attachments(&state2).await;
    assert!(!uploads.join(&attachment_id).exists());
    assert!(!sidecar.exists());
    assert!(outside.exists());
    assert!(evil.exists());

    drop(local2);
    drop(state2);
    cleanup_db(&db);
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn conversation_media_serves_embedded_media_and_rejects_tampering() {
    let root = temp_dir("media");
    let transcript = root.join("session.jsonl");
    let png = png_bytes();
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let pdf = b"%PDF-1.4 synthetic".to_vec();
    let pdf_b64 = base64::engine::general_purpose::STANDARD.encode(&pdf);
    let sidechain_line = json!({
        "type": "user",
        "sessionId": SID,
        "isSidechain": true,
        "uuid": "u-side",
        "timestamp": "2026-12-17T10:00:00.000Z",
        "message": {
            "role": "user",
            "content": [{
                "type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": png_b64}
            }]
        }
    })
    .to_string();
    let rows = [
        json!({
            "type": "user",
            "sessionId": SID,
            "uuid": "u1",
            "timestamp": "2026-12-17T10:00:00.000Z",
            "message": {
                "role": "user",
                "content": [
                    {"type": "text", "text": "Look"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": png_b64}},
                ]
            }
        }),
        json!({
            "type": "assistant",
            "sessionId": SID,
            "uuid": "a1",
            "timestamp": "2026-12-17T10:00:01.000Z",
            "message": {
                "id": "m1",
                "role": "assistant",
                "content": [
                    {"type": "text", "text": "Here"},
                    {
                        "type": "document",
                        "name": "spec.txt",
                        "source": {"type": "text", "media_type": "text/plain; charset=utf-8", "data": "hello doc"}
                    },
                ]
            }
        }),
        json!({
            "type": "user",
            "sessionId": SID,
            "uuid": "u2",
            "timestamp": "2026-12-17T10:00:02.000Z",
            "message": {
                "role": "user",
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "call_1",
                    "is_error": false,
                    "content": [
                        {"type": "text", "text": "ok"},
                        {"type": "image", "source": {"type": "base64", "data": png_b64}},
                    ]
                }]
            }
        }),
        json!({
            "type": "attachment",
            "sessionId": SID,
            "uuid": "att1",
            "renderedRole": "user",
            "timestamp": "2026-12-17T10:00:03.000Z",
            "attachment": {
                "type": "file",
                "filename": "notes.txt",
                "content": {"type": "text", "file": {"content": "file content"}}
            }
        }),
        json!({
            "type": "attachment",
            "sessionId": SID,
            "uuid": "att2",
            "renderedRole": "user",
            "timestamp": "2026-12-17T10:00:04.000Z",
            "attachment": {
                "type": "file",
                "filename": "doc.pdf",
                "content": {"type": "pdf", "file": {"base64": pdf_b64, "originalSize": pdf.len()}}
            }
        }),
        json!({
            "type": "attachment",
            "sessionId": SID,
            "uuid": "att3",
            "renderedRole": "user",
            "timestamp": "2026-12-17T10:00:05.000Z",
            "attachment": {
                "type": "file",
                "filename": "scan.pdf",
                "content": {"type": "pdf", "file": {"originalSize": 99}}
            }
        }),
    ];
    let mut content = String::new();
    let sidechain_start = content.len() as u64;
    content.push_str(&sidechain_line);
    let sidechain_end = content.len() as u64;
    content.push('\n');
    for row in &rows {
        content.push_str(&row.to_string());
        content.push('\n');
    }
    std::fs::write(&transcript, content).unwrap();

    let (state, _rx) = new_state_with(Config::default(), Arc::new(ImmediateSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);
    send_session_start(&local, SID, &transcript).await;

    let (status, page) = send_json(
        &local,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/conversation"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = page["items"].as_array().unwrap();
    let kinds: Vec<&str> = items
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "user_message",
            "assistant_message",
            "tool_result",
            "user_message",
            "user_message",
            "user_message"
        ]
    );

    let user_image = &items[0]["blocks"][1];
    assert_eq!(user_image["type"], "image");
    assert_eq!(user_image["media_type"], "image/png");
    assert!(user_image["media_id"].is_string());
    assert!(user_image["media_id"].as_str().unwrap().len() < 300);

    let assistant_doc = &items[1]["blocks"][1];
    assert_eq!(assistant_doc["type"], "document");
    assert_eq!(assistant_doc["name"], "spec.txt");
    assert_eq!(assistant_doc["media_type"], "text/plain; charset=utf-8");
    assert!(assistant_doc["media_id"].is_string());

    let tool_media = &items[2]["media"][0];
    assert_eq!(items[2]["image_count"], 1);
    assert!(tool_media["id"].is_string());

    let text_attachment = &items[3]["blocks"][0];
    assert_eq!(text_attachment["type"], "document");
    assert_eq!(text_attachment["name"], "notes.txt");
    assert!(text_attachment["media_id"].is_string());
    let pdf_attachment = &items[4]["blocks"][0];
    assert_eq!(pdf_attachment["name"], "doc.pdf");
    assert!(pdf_attachment["media_id"].is_string());
    let external_pdf = &items[5]["blocks"][0];
    assert_eq!(external_pdf["name"], "scan.pdf");
    assert!(external_pdf["media_id"].is_null());
    assert_eq!(external_pdf["byte_size"], 99);

    let page_text = page.to_string();
    for forbidden in [
        png_b64.as_str(),
        pdf_b64.as_str(),
        "hello doc",
        "file content",
        "SIDE",
    ] {
        assert!(!page_text.contains(forbidden), "page leaked {forbidden}");
    }

    let media_ids = [
        user_image["media_id"].as_str().unwrap().to_string(),
        assistant_doc["media_id"].as_str().unwrap().to_string(),
        tool_media["id"].as_str().unwrap().to_string(),
        text_attachment["media_id"].as_str().unwrap().to_string(),
        pdf_attachment["media_id"].as_str().unwrap().to_string(),
    ];
    let expected = [
        ("image/png", png.clone()),
        ("application/octet-stream", b"hello doc".to_vec()),
        ("image/png", png.clone()),
        ("application/octet-stream", b"file content".to_vec()),
        ("application/octet-stream", pdf.clone()),
    ];
    for (id, (content_type, bytes)) in media_ids.iter().zip(expected) {
        let (status, headers, body) = request(
            &local,
            Method::GET,
            &format!("/api/v1/sessions/{SID}/media/{id}"),
            None,
            None,
            Body::empty(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "media {id}");
        assert_eq!(headers["content-type"], content_type);
        assert_eq!(body, bytes);
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'none'; sandbox"
        );
        assert_eq!(headers["cache-control"], "private, no-store");
        let disposition = headers["content-disposition"].to_str().unwrap();
        if content_type == "image/png" {
            assert!(disposition.starts_with("inline;"));
        } else {
            assert!(disposition.starts_with("attachment;"));
        }
    }

    let (status, headers, _) = request(
        &local,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/media/{}", media_ids[3]),
        None,
        None,
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-attachment-name"], "notes.txt");

    let tampered = format!("{}A", &media_ids[0][..media_ids[0].len().saturating_sub(1)]);
    let (status, tampered_body) = send_json(
        &local,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/media/{tampered}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(tampered_body["error"], "media_not_found");

    let (status, _) = send_json(
        &remote,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/media/{}", media_ids[0]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send_json(
        &local,
        Method::GET,
        &format!("/api/v1/sessions/{SID2}/media/{}", media_ids[0]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    send_session_start(&local, SID2, &transcript).await;
    let (status, wrong_session) = send_json(
        &local,
        Method::GET,
        &format!("/api/v1/sessions/{SID2}/media/{}", media_ids[0]),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(wrong_session["error"], "media_not_found");

    // A validly signed media id for a sidechain row is still rejected.
    let hash: String = Sha256::digest(sidechain_line.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let raw_id = format!("v1|{sidechain_start}|{sidechain_end}|c0|{hash}");
    let sidechain_media_id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw_id);
    let (status, sidechain_body) = send_json(
        &local,
        Method::GET,
        &format!("/api/v1/sessions/{SID}/media/{sidechain_media_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(sidechain_body["error"], "media_not_found");

    let _ = std::fs::remove_dir_all(&root);
}
