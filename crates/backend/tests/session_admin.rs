//! Session creation, project listing, and archiving API tests.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use crc_backend::{
    build_local_router, build_remote_router, new_state, new_state_with, Config,
    PromptSubmissionRequest, PromptSubmitOutcome, PromptSubmitter,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const LOOPBACK: &str = "127.0.0.1:50000";

fn config() -> Config {
    Config {
        interaction_ttl_ms: 5000,
        prompt_confirm_timeout_ms: 1000,
        automation_submit_timeout_ms: 1000,
        ..Config::default()
    }
}

#[derive(Clone)]
enum FakeResult {
    Submitted,
    Uncertain,
    Failed(String),
}

struct FakeControl {
    projects: Result<Vec<String>, String>,
    create: FakeResult,
    archive: FakeResult,
    create_calls: AtomicUsize,
    archive_calls: AtomicUsize,
}

impl FakeControl {
    fn new() -> Self {
        Self {
            projects: Ok(vec!["alpha".to_string(), "beta".to_string()]),
            create: FakeResult::Submitted,
            archive: FakeResult::Submitted,
            create_calls: AtomicUsize::new(0),
            archive_calls: AtomicUsize::new(0),
        }
    }

    fn outcome(result: &FakeResult) -> Result<PromptSubmitOutcome, String> {
        match result {
            FakeResult::Submitted => Ok(PromptSubmitOutcome::Submitted {
                detail: Some("ok".to_string()),
            }),
            FakeResult::Uncertain => Ok(PromptSubmitOutcome::Uncertain {
                detail: "timed out".to_string(),
            }),
            FakeResult::Failed(message) => Err(message.clone()),
        }
    }
}

impl PromptSubmitter for FakeControl {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async { Err("unused".to_string()) })
    }

    fn list_projects<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, String>> + Send + 'a>> {
        let result = self.projects.clone();
        Box::pin(async move { result })
    }

    fn create_session<'a>(
        &'a self,
        _request: crc_backend::CreateSessionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        self.create_calls.fetch_add(1, Ordering::SeqCst);
        let result = self.create.clone();
        Box::pin(async move { Self::outcome(&result) })
    }

    fn archive_session<'a>(
        &'a self,
        _request: crc_backend::ArchiveSessionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        self.archive_calls.fetch_add(1, Ordering::SeqCst);
        let result = self.archive.clone();
        Box::pin(async move { Self::outcome(&result) })
    }
}

async fn send_json(
    router: &Router,
    method: Method,
    uri: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    let body = match body {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    let mut req = builder.body(body).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn hook(router: &Router, session_id: &str, event: &str, extra: Value) {
    let mut payload = json!({
        "session_id": session_id,
        "cwd": "C:\\work\\demo-project",
        "transcript_path": "C:\\work\\demo-project\\transcript.jsonl",
        "hook_event_name": event,
    });
    if let Some(extra_obj) = extra.as_object() {
        for (k, v) in extra_obj {
            payload[k] = v.clone();
        }
    }
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/hooks/ingest")
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
    let _ = router.clone().oneshot(req).await.unwrap();
}

#[tokio::test]
async fn lists_projects_and_reports_unavailable_automation() {
    let submitter = Arc::new(FakeControl::new());
    let (state, _rx) = new_state_with(config(), submitter);
    let router = build_local_router(state);
    let (status, body) = send_json(&router, Method::GET, "/api/v1/projects", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["projects"], json!(["alpha", "beta"]));

    let (state, _rx) = new_state();
    let router = build_local_router(state);
    let (status, body) = send_json(&router, Method::GET, "/api/v1/projects", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "automation_unavailable");
}

#[tokio::test]
async fn create_session_validates_and_correlates_hook_prompt() {
    let submitter = Arc::new(FakeControl::new());
    let (state, _rx) = new_state_with(config(), submitter.clone());
    let router = build_local_router(state);

    for (body, error) in [
        (json!({"project": " ", "prompt": "hi"}), "invalid_project"),
        (json!({"project": "alpha", "prompt": " "}), "invalid_prompt"),
        (
            json!({"project": "alpha", "prompt": "hi", "client_request_id": "\u{1}"}),
            "invalid_client_request_id",
        ),
    ] {
        let (status, response) =
            send_json(&router, Method::POST, "/api/v1/sessions", Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(response["error"], error);
    }

    let create_router = router.clone();
    let handle = tokio::spawn(async move {
        send_json(
            &create_router,
            Method::POST,
            "/api/v1/sessions",
            Some(&json!({
                "project": "alpha",
                "prompt": "Build the feature",
                "client_request_id": "create-1"
            })),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    hook(
        &router,
        "session-new",
        "UserPromptSubmit",
        json!({"prompt": "Build the feature"}),
    )
    .await;
    let (status, body) = handle.await.unwrap();
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["status"], "created");
    assert_eq!(body["session"]["id"], "session-new");
    assert_eq!(submitter.create_calls.load(Ordering::SeqCst), 1);

    // Idempotent retry returns the same creation without invoking automation again.
    let (status, again) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions",
        Some(&json!({
            "project": "alpha",
            "prompt": "Build the feature",
            "client_request_id": "create-1"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(again["creation_id"], body["creation_id"]);
    assert_eq!(submitter.create_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn create_session_reports_pending_and_failure() {
    let mut fake = FakeControl::new();
    fake.create = FakeResult::Uncertain;
    let submitter = Arc::new(fake);
    let (state, _rx) = new_state_with(config(), submitter.clone());
    let router = build_local_router(state);
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions",
        Some(&json!({"project": "alpha", "prompt": "Later", "client_request_id": "pending-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(body["status"], "pending");
    let (status, again) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions",
        Some(&json!({"project": "alpha", "prompt": "Later", "client_request_id": "pending-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(again["creation_id"], body["creation_id"]);
    assert_eq!(submitter.create_calls.load(Ordering::SeqCst), 1);

    let mut failing = FakeControl::new();
    failing.create = FakeResult::Failed("desktop locked".to_string());
    let (state, _rx) = new_state_with(config(), Arc::new(failing));
    let router = build_local_router(state);
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions",
        Some(&json!({"project": "alpha", "prompt": "Now", "client_request_id": "fail-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"], "automation_failed");
}

#[tokio::test]
async fn archive_hides_session_and_emits_event() {
    let submitter = Arc::new(FakeControl::new());
    let (state, mut rx) = new_state_with(config(), submitter.clone());
    let router = build_local_router(state);
    hook(&router, "session-archive", "SessionStart", json!({})).await;
    hook(
        &router,
        "session-archive",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo hi"},
            "tool_use_id": "call-archive",
        }),
    )
    .await;
    let (_, pending) = send_json(
        &router,
        Method::GET,
        "/api/v1/interactions?status=pending",
        None,
    )
    .await;
    let interaction_id = pending["interactions"][0]["id"]
        .as_str()
        .expect("pending interaction created")
        .to_string();

    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions/session-archive/archive",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "archived");
    assert_eq!(body["session"]["archived"], true);
    assert_eq!(submitter.archive_calls.load(Ordering::SeqCst), 1);

    let (_, list) = send_json(&router, Method::GET, "/api/v1/sessions", None).await;
    assert_eq!(list["sessions"], json!([]));
    let (_, pending) = send_json(
        &router,
        Method::GET,
        "/api/v1/interactions?status=pending",
        None,
    )
    .await;
    assert_eq!(pending["interactions"], json!([]));
    let (_, interaction) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/interactions/{interaction_id}"),
        None,
    )
    .await;
    assert_eq!(interaction["interaction"]["status"], "EXPIRED");
    let (status, _) = send_json(
        &router,
        Method::GET,
        "/api/v1/sessions/session-archive",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, again) = send_json(
        &router,
        Method::POST,
        "/api/v1/sessions/session-archive/archive",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["status"], "archived");
    assert_eq!(submitter.archive_calls.load(Ordering::SeqCst), 1);

    let mut saw_archived = false;
    while let Ok(event) = rx.try_recv() {
        if event.kind == "SessionArchived" && event.session_id == "session-archive" {
            saw_archived = true;
        }
    }
    assert!(saw_archived);
}

#[tokio::test]
async fn new_routes_require_auth_on_remote_router() {
    let submitter = Arc::new(FakeControl::new());
    let (state, _rx) = new_state_with(config(), submitter);
    let router = build_remote_router(state);
    for (method, path) in [
        (Method::GET, "/api/v1/projects"),
        (Method::POST, "/api/v1/sessions"),
        (Method::POST, "/api/v1/sessions/session-1/archive"),
    ] {
        let (status, _) = send_json(&router, method, path, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}
