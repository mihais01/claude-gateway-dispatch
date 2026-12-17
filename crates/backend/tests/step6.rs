//! Step 6 tests: notification engine, ntfy provider, reminders, quiet hours, retries, persistence.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use crc_backend::{
    build_local_router, new_state_with_notifications, open_persistent_state_with_notifications,
    Config, NoopNotificationProvider, NotificationMessage, NotificationProvider,
    NotificationReceipt, NtfyProvider, PromptSubmissionRequest, PromptSubmitOutcome,
    PromptSubmitter,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

const LOOPBACK: &str = "127.0.0.1:50000";

struct NoopSubmitter;

impl PromptSubmitter for NoopSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async { Err("unused".to_string()) })
    }
}

#[derive(Default)]
struct CapturingProvider {
    messages: Mutex<Vec<NotificationMessage>>,
    fail_remaining: AtomicUsize,
    configured: bool,
}

impl CapturingProvider {
    fn configured() -> Arc<Self> {
        Arc::new(Self {
            messages: Mutex::new(Vec::new()),
            fail_remaining: AtomicUsize::new(0),
            configured: true,
        })
    }

    fn failing(times: usize) -> Arc<Self> {
        Arc::new(Self {
            messages: Mutex::new(Vec::new()),
            fail_remaining: AtomicUsize::new(times),
            configured: true,
        })
    }

    fn snapshot(&self) -> Vec<NotificationMessage> {
        self.messages.lock().unwrap().clone()
    }

    fn clear(&self) {
        self.messages.lock().unwrap().clear();
    }
}

impl NotificationProvider for CapturingProvider {
    fn provider_name(&self) -> &'static str {
        "capture"
    }

    fn is_configured(&self) -> bool {
        self.configured
    }

    fn send<'a>(
        &'a self,
        message: NotificationMessage,
    ) -> Pin<Box<dyn Future<Output = Result<NotificationReceipt, String>> + Send + 'a>> {
        Box::pin(async move {
            let remaining = self.fail_remaining.load(Ordering::SeqCst);
            if remaining > 0 {
                self.fail_remaining.fetch_sub(1, Ordering::SeqCst);
                return Err("simulated provider failure".to_string());
            }
            if !self.configured {
                return Err("not configured".to_string());
            }
            self.messages.lock().unwrap().push(message);
            Ok(NotificationReceipt {
                provider_id: Some("capture-1".to_string()),
            })
        })
    }
}

struct BlockingProvider;

impl NotificationProvider for BlockingProvider {
    fn provider_name(&self) -> &'static str {
        "blocking"
    }

    fn is_configured(&self) -> bool {
        true
    }

    fn send<'a>(
        &'a self,
        _message: NotificationMessage,
    ) -> Pin<Box<dyn Future<Output = Result<NotificationReceipt, String>> + Send + 'a>> {
        Box::pin(std::future::pending())
    }
}

fn config() -> Config {
    Config {
        interaction_ttl_ms: 5000,
        pairing_ttl_ms: 5000,
        prompt_confirm_timeout_ms: 5000,
        automation_submit_timeout_ms: 2000,
        notification_reminder_ms: 0,
        notification_retry_base_ms: 5,
        notification_max_attempts: 3,
        ..Config::default()
    }
}

fn temp_db_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("crc-step6-tests");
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

async fn send(
    router: &Router,
    method: Method,
    uri: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if body.is_some() {
        builder = builder.header("accept", "application/json");
    }
    let request_body = match body {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    let mut req = builder.body(request_body).unwrap();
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

async fn hook(router: &Router, session_id: &str, event: &str, extra: Value) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "cwd": "C:\\\\work\\\\demo-project",
        "transcript_path": "C:\\\\work\\\\demo-project\\\\transcript.jsonl",
        "hook_event_name": event,
    });
    if let Some(extra_obj) = extra.as_object() {
        for (key, value) in extra_obj {
            payload[key] = value.clone();
        }
    }
    let (status, body) = send(router, Method::POST, "/api/v1/hooks/ingest", Some(&payload)).await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn wait_for<F: Fn() -> bool>(condition: F, label: &str) {
    for _ in 0..400 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {label}");
}

async fn notifications_list(router: &Router) -> Vec<Value> {
    let (status, body) = send(router, Method::GET, "/api/v1/notifications?limit=100", None).await;
    assert_eq!(status, StatusCode::OK);
    body["notifications"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[tokio::test]
async fn permission_and_turn_notifications_are_privacy_safe_by_default() {
    let provider = CapturingProvider::configured();
    let (state, _rx) =
        new_state_with_notifications(config(), Arc::new(NoopSubmitter), provider.clone());
    let router = build_local_router(state);

    hook(&router, "s1", "SessionStart", json!({"source": "startup"})).await;
    hook(
        &router,
        "s1",
        "UserPromptSubmit",
        json!({"prompt": "secret business logic", "prompt_id": "p1"}),
    )
    .await;
    let request = hook(
        &router,
        "s1",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "rm -rf secret-folder", "description": "delete"},
            "prompt_id": "p1"
        }),
    )
    .await;
    let interaction_id = request["interaction_id"].as_str().unwrap().to_string();
    hook(
        &router,
        "s1",
        "Stop",
        json!({
            "last_assistant_message": "secret final answer",
            "prompt_id": "p1",
            "background_tasks": [],
            "session_crons": []
        }),
    )
    .await;

    wait_for(
        || provider.snapshot().len() >= 2,
        "permission and turn notifications",
    )
    .await;
    let messages = provider.snapshot();
    let permission = messages
        .iter()
        .find(|message| message.title == "Permission needed")
        .expect("permission notification");
    assert_eq!(permission.priority.as_u8(), 4);
    assert!(permission.body.contains("Bash"));
    assert!(!permission.body.contains("secret"));
    assert!(!permission.body.contains("demo-project"));
    assert!(permission.tags.contains(&"warning".to_string()));
    let click = permission.click_url.as_deref().unwrap();
    assert_eq!(
        click,
        format!("claude-remote-control://session/s1?interaction={interaction_id}")
    );
    assert_eq!(permission.actions.len(), 1);
    assert_eq!(permission.actions[0]["action"], "view");
    assert_eq!(permission.actions[0]["url"], click);

    let turn = messages
        .iter()
        .find(|message| message.title == "Claude finished responding")
        .expect("turn notification");
    assert_eq!(turn.priority.as_u8(), 3);
    assert_eq!(turn.body, "Claude finished responding.");
    assert!(!turn.body.contains("secret"));
    assert_eq!(
        turn.click_url.as_deref(),
        Some("claude-remote-control://session/s1")
    );

    let records = notifications_list(&router).await;
    assert_eq!(records.len(), 2);
    assert!(records
        .iter()
        .all(|record| record["status"] == "SENT" && record["created_at"].as_u64().is_some()));

    // Enable detailed content + project name through the settings API.
    let (status, updated) = send(
        &router,
        Method::PUT,
        "/api/v1/notifications/settings",
        Some(&json!({"privacy_safe_content": false, "include_project_name": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["settings"]["privacy_safe_content"], false);
    assert_eq!(updated["settings"]["include_project_name"], true);
    assert_eq!(updated["provider"], "capture");
    assert_eq!(updated["provider_configured"], true);

    provider.clear();
    hook(
        &router,
        "s1",
        "UserPromptSubmit",
        json!({"prompt": "another prompt", "prompt_id": "p2"}),
    )
    .await;
    hook(
        &router,
        "s1",
        "Stop",
        json!({
            "last_assistant_message": "detailed answer text",
            "prompt_id": "p2",
            "background_tasks": [],
            "session_crons": []
        }),
    )
    .await;
    wait_for(
        || !provider.snapshot().is_empty(),
        "detailed turn notification",
    )
    .await;
    let detailed = &provider.snapshot()[0];
    assert!(detailed.body.contains("detailed answer text"));
    assert!(detailed.body.contains("demo-project"));

    // Duplicate hook payload (same prompt_id) is ignored and does not duplicate notifications.
    provider.clear();
    hook(
        &router,
        "s1",
        "Stop",
        json!({
            "last_assistant_message": "detailed answer text",
            "prompt_id": "p2",
            "background_tasks": [],
            "session_crons": []
        }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(provider.snapshot().is_empty());
}

#[tokio::test]
async fn quiet_hours_mute_filters_and_urgent_bypass() {
    let provider = CapturingProvider::configured();
    let (state, _rx) =
        new_state_with_notifications(config(), Arc::new(NoopSubmitter), provider.clone());
    let router = build_local_router(state);

    hook(&router, "s1", "SessionStart", json!({"source": "startup"})).await;
    let now_minutes = {
        let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
        u32::from(now.hour()) * 60 + u32::from(now.minute())
    };
    let start = (now_minutes + 1439) % 1440;
    let end = (now_minutes + 2) % 1440;
    let (status, _) = send(
        &router,
        Method::PUT,
        "/api/v1/notifications/settings",
        Some(&json!({
            "quiet_hours_enabled": true,
            "quiet_hours_start_minutes": start,
            "quiet_hours_end_minutes": end,
            "quiet_hours_bypass_urgent": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Non-urgent turn completion is suppressed during quiet hours.
    hook(
        &router,
        "s1",
        "UserPromptSubmit",
        json!({"prompt": "during quiet hours", "prompt_id": "q1"}),
    )
    .await;
    hook(
        &router,
        "s1",
        "Stop",
        json!({"last_assistant_message": "done", "prompt_id": "q1"}),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(provider.snapshot().is_empty());
    let records = notifications_list(&router).await;
    let suppressed = records
        .iter()
        .find(|record| record["kind"] == "turn_completed")
        .expect("turn record");
    assert_eq!(suppressed["status"], "SUPPRESSED");
    assert_eq!(suppressed["reason"], "quiet_hours");

    // High-priority permission request bypasses quiet hours.
    hook(
        &router,
        "s1",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo urgent"},
            "prompt_id": "q1"
        }),
    )
    .await;
    wait_for(
        || !provider.snapshot().is_empty(),
        "urgent permission notification",
    )
    .await;
    assert_eq!(provider.snapshot()[0].title, "Permission needed");

    // Per-session mute suppresses everything for that session.
    provider.clear();
    let (status, prefs) = send(
        &router,
        Method::PUT,
        "/api/v1/sessions/s1/notifications",
        Some(&json!({"muted": true, "reminders_enabled": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(prefs["session"]["muted"], true);
    hook(
        &router,
        "s1",
        "UserPromptSubmit",
        json!({"prompt": "second", "prompt_id": "q2"}),
    )
    .await;
    hook(
        &router,
        "s1",
        "Stop",
        json!({"last_assistant_message": "done 2", "prompt_id": "q2"}),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(provider.snapshot().is_empty());
    let records = notifications_list(&router).await;
    assert!(records
        .iter()
        .any(|record| record["kind"] == "turn_completed"
            && record["status"] == "SUPPRESSED"
            && record["reason"] == "session_muted"));

    // Unmute, disable urgent bypass: permission is now suppressed.
    send(
        &router,
        Method::PUT,
        "/api/v1/sessions/s1/notifications",
        Some(&json!({"muted": false, "reminders_enabled": true})),
    )
    .await;
    send(
        &router,
        Method::PUT,
        "/api/v1/notifications/settings",
        Some(&json!({"quiet_hours_bypass_urgent": false})),
    )
    .await;
    hook(
        &router,
        "s1",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo blocked"},
            "prompt_id": "q2"
        }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(provider.snapshot().is_empty());
    let records = notifications_list(&router).await;
    assert!(records
        .iter()
        .any(|record| record["kind"] == "permission_required"
            && record["status"] == "SUPPRESSED"
            && record["reason"] == "quiet_hours"));

    // Invalid settings are rejected.
    let (status, _) = send(
        &router,
        Method::PUT,
        "/api/v1/notifications/settings",
        Some(&json!({"quiet_hours_start_minutes": 5000})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &router,
        Method::PUT,
        "/api/v1/sessions/missing/notifications",
        Some(&json!({"muted": true})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn permission_reminder_fires_until_resolved_and_is_cancelled_on_resolve() {
    let mut cfg = config();
    cfg.interaction_ttl_ms = 5000;
    cfg.notification_reminder_ms = 60;
    let provider = CapturingProvider::configured();
    let (state, _rx) = new_state_with_notifications(cfg, Arc::new(NoopSubmitter), provider.clone());
    let router = build_local_router(state);

    hook(&router, "s1", "SessionStart", json!({"source": "startup"})).await;
    let first = hook(
        &router,
        "s1",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo waiting"},
            "prompt_id": "r1"
        }),
    )
    .await;
    let first_id = first["interaction_id"].as_str().unwrap().to_string();
    wait_for(
        || {
            provider
                .snapshot()
                .iter()
                .any(|message| message.title == "Permission still waiting")
        },
        "permission reminder",
    )
    .await;
    let messages = provider.snapshot();
    let reminder = messages
        .iter()
        .find(|message| message.title == "Permission still waiting")
        .unwrap();
    assert_eq!(reminder.priority.as_u8(), 5);
    assert!(reminder.tags.contains(&"bell".to_string()));
    assert!(reminder.click_url.as_deref().unwrap().contains(&first_id));
    assert!(reminder.body.contains("Bash"));
    assert!(!reminder.body.contains("echo waiting"));

    // Resolve the first request; second request is resolved before reminder delay.
    let (status, _) = send(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{first_id}/respond"),
        Some(&json!({"action": "approve", "session_id": "s1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    provider.clear();

    let second = hook(
        &router,
        "s1",
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo quick"},
            "prompt_id": "r2"
        }),
    )
    .await;
    let second_id = second["interaction_id"].as_str().unwrap();
    let (status, _) = send(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{second_id}/respond"),
        Some(&json!({"action": "reject", "session_id": "s1", "message": "no"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(
        !provider
            .snapshot()
            .iter()
            .any(|message| message.title == "Permission still waiting"),
        "resolved interaction should not produce a reminder"
    );
}

#[tokio::test]
async fn retries_then_succeeds_and_failed_delivery_is_audited_and_test_endpoint_works() {
    let provider = CapturingProvider::failing(2);
    let mut cfg = config();
    cfg.notification_max_attempts = 3;
    let (state, _rx) =
        new_state_with_notifications(cfg.clone(), Arc::new(NoopSubmitter), provider.clone());
    let router = build_local_router(state);
    hook(&router, "s1", "SessionStart", json!({"source": "startup"})).await;
    hook(
        &router,
        "s1",
        "UserPromptSubmit",
        json!({"prompt": "retry me", "prompt_id": "retry-1"}),
    )
    .await;
    hook(
        &router,
        "s1",
        "Stop",
        json!({"last_assistant_message": "done", "prompt_id": "retry-1"}),
    )
    .await;
    wait_for(
        || {
            provider
                .snapshot()
                .iter()
                .any(|message| message.title == "Claude finished responding")
        },
        "retry success",
    )
    .await;
    let records = notifications_list(&router).await;
    let sent = records
        .iter()
        .find(|record| record["kind"] == "turn_completed")
        .unwrap();
    assert_eq!(sent["status"], "SENT");
    assert_eq!(sent["attempts"], 3);

    // Permanent failure.
    let failing = CapturingProvider::failing(100);
    let mut cfg2 = cfg.clone();
    cfg2.notification_max_attempts = 2;
    let (state2, _rx2) =
        new_state_with_notifications(cfg2, Arc::new(NoopSubmitter), failing.clone());
    let router2 = build_local_router(state2);
    hook(&router2, "s2", "SessionStart", json!({"source": "startup"})).await;
    hook(
        &router2,
        "s2",
        "Stop",
        json!({"last_assistant_message": "err", "prompt_id": "fail-1"}),
    )
    .await;
    wait_for(
        || failing.fail_remaining.load(Ordering::SeqCst) == 98,
        "failed attempts",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let records = notifications_list(&router2).await;
    let failed = records
        .iter()
        .find(|record| record["kind"] == "turn_completed")
        .unwrap();
    assert_eq!(failed["status"], "FAILED");
    assert_eq!(failed["attempts"], 2);
    assert!(failed["error"].as_str().unwrap().contains("simulated"));
    let (_, audit) = send(&router2, Method::GET, "/api/v1/audit?limit=20", None).await;
    assert!(audit["audit"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["action"] == "notification.failed"));

    // Test notification endpoint: success, failure, and unconfigured provider.
    let (status, body) = send(&router, Method::POST, "/api/v1/notifications/test", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["notification"]["kind"], "test");
    assert_eq!(body["notification"]["status"], "SENT");

    let (status, body) = send(&router2, Method::POST, "/api/v1/notifications/test", None).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"], "notification_delivery_failed");

    let (state3, _rx3) = new_state_with_notifications(
        cfg,
        Arc::new(NoopSubmitter),
        Arc::new(NoopNotificationProvider),
    );
    let router3 = build_local_router(state3);
    let (status, body) = send(&router3, Method::POST, "/api/v1/notifications/test", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "provider_not_configured");
    let (_, settings) = send(
        &router3,
        Method::GET,
        "/api/v1/notifications/settings",
        None,
    )
    .await;
    assert_eq!(settings["provider_configured"], false);
    assert_eq!(settings["enabled"], false);
}

#[tokio::test]
async fn notification_settings_and_outbox_persist_and_pending_rows_resume_after_restart() {
    let path = temp_db_path("notifications");
    let mut cfg = config();
    cfg.notification_reminder_ms = 0;
    let (state1, _rx1) = open_persistent_state_with_notifications(
        cfg.clone(),
        Arc::new(NoopSubmitter),
        Arc::new(BlockingProvider),
        &path,
    )
    .await
    .unwrap();
    let router1 = build_local_router(state1.clone());
    hook(&router1, "s1", "SessionStart", json!({"source": "startup"})).await;
    let (status, _) = send(
        &router1,
        Method::PUT,
        "/api/v1/notifications/settings",
        Some(&json!({
            "privacy_safe_content": false,
            "include_project_name": true,
            "quiet_hours_enabled": true,
            "quiet_hours_start_minutes": 0,
            "quiet_hours_end_minutes": 1,
            "permission_reminder_ms": 12345
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &router1,
        Method::PUT,
        "/api/v1/sessions/s1/notifications",
        Some(&json!({"muted": false, "reminders_enabled": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    hook(
        &router1,
        "s1",
        "UserPromptSubmit",
        json!({"prompt": "persist notification", "prompt_id": "persist-1"}),
    )
    .await;
    hook(
        &router1,
        "s1",
        "Stop",
        json!({"last_assistant_message": "persisted answer", "prompt_id": "persist-1"}),
    )
    .await;
    let mut saw_pending = false;
    for _ in 0..200 {
        if notifications_list(&router1)
            .await
            .iter()
            .any(|record| record["status"] == "PENDING")
        {
            saw_pending = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(saw_pending, "pending notification outbox row should appear");
    state1.close_store().await;
    drop(router1);

    let provider2 = CapturingProvider::configured();
    let (state2, _rx2) = open_persistent_state_with_notifications(
        cfg,
        Arc::new(NoopSubmitter),
        provider2.clone(),
        &path,
    )
    .await
    .unwrap();
    let router2 = build_local_router(state2.clone());
    wait_for(
        || {
            provider2
                .snapshot()
                .iter()
                .any(|message| message.title == "Claude finished responding")
        },
        "resumed pending notification",
    )
    .await;
    let resumed = &provider2.snapshot()[0];
    assert!(resumed.body.contains("persisted answer"));
    assert!(resumed.body.contains("demo-project"));
    let (_, settings) = send(
        &router2,
        Method::GET,
        "/api/v1/notifications/settings",
        None,
    )
    .await;
    assert_eq!(settings["settings"]["privacy_safe_content"], false);
    assert_eq!(settings["settings"]["include_project_name"], true);
    assert_eq!(settings["settings"]["quiet_hours_enabled"], true);
    assert_eq!(settings["settings"]["quiet_hours_start_minutes"], 0);
    assert_eq!(settings["settings"]["quiet_hours_end_minutes"], 1);
    assert_eq!(settings["settings"]["permission_reminder_ms"], 12345);
    let sessions = settings["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["session_id"], "s1");
    assert_eq!(sessions[0]["reminders_enabled"], false);
    let records = notifications_list(&router2).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["status"], "SENT");

    state2.close_store().await;
    cleanup_db(&path);
}

async fn spawn_mock_ntfy(status: u16, response_body: &'static str) -> (String, Arc<Mutex<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(String::new()));
    let captured_clone = captured.clone();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut buffer = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let n = match stream.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                raw.extend_from_slice(&buffer[..n]);
                if header_end.is_none() {
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos);
                        let head = String::from_utf8_lossy(&raw[..pos]).to_string();
                        for line in head.lines() {
                            if let Some((key, value)) = line.split_once(':') {
                                if key.trim().eq_ignore_ascii_case("content-length") {
                                    content_length = value.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(pos) = header_end {
                    if raw.len() >= pos + 4 + content_length {
                        break;
                    }
                }
            }
            *captured_clone.lock().unwrap() = String::from_utf8_lossy(&raw).to_string();
            let response = format!(
                "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.flush().await;
        }
    });
    (format!("http://{addr}"), captured)
}

#[tokio::test]
async fn ntfy_provider_sends_expected_json_and_auth_headers() {
    let (base_url, captured) = spawn_mock_ntfy(200, r#"{"id":"ntfy-123"}"#).await;
    let provider = NtfyProvider::new(
        &base_url,
        "crc_topic",
        Some("secret-token"),
        None,
        None,
        Duration::from_secs(2),
    )
    .unwrap();
    let receipt = provider
        .send(NotificationMessage {
            title: "Permission needed".to_string(),
            body: "Claude needs permission to use Bash.".to_string(),
            priority: crc_backend::NotificationPriority::Urgent,
            tags: vec!["warning".to_string(), "lock".to_string()],
            click_url: Some("claude-remote-control://session/s1?interaction=i1".to_string()),
            actions: vec![json!({"action":"view","label":"Open","url":"claude-remote-control://session/s1?interaction=i1"})],
        })
        .await
        .unwrap();
    assert_eq!(receipt.provider_id.as_deref(), Some("ntfy-123"));
    let raw = captured.lock().unwrap().clone();
    assert!(raw.starts_with("POST / HTTP/1.1"), "request line: {raw}");
    let lower = raw.to_ascii_lowercase();
    assert!(lower.contains("authorization: bearer secret-token"));
    assert!(lower.contains("content-type: application/json"));
    let body = raw.split("\r\n\r\n").nth(1).unwrap();
    let json: Value = serde_json::from_str(body).unwrap();
    assert_eq!(json["topic"], "crc_topic");
    assert_eq!(json["title"], "Permission needed");
    assert_eq!(json["message"], "Claude needs permission to use Bash.");
    assert_eq!(json["priority"], 5);
    assert_eq!(json["tags"], json!(["warning", "lock"]));
    assert_eq!(
        json["click"],
        "claude-remote-control://session/s1?interaction=i1"
    );
    assert_eq!(json["actions"][0]["action"], "view");

    // Basic auth and HTTP error handling.
    let (error_url, captured_error) = spawn_mock_ntfy(403, r#"{"error":"forbidden"}"#).await;
    let failing = NtfyProvider::new(
        &error_url,
        "crc_topic",
        None,
        Some("user"),
        Some("pass"),
        Duration::from_secs(2),
    )
    .unwrap();
    let error = failing
        .send(NotificationMessage {
            title: "t".to_string(),
            body: "b".to_string(),
            priority: crc_backend::NotificationPriority::Default,
            tags: vec![],
            click_url: None,
            actions: vec![],
        })
        .await
        .unwrap_err();
    assert!(error.contains("HTTP 403"));
    let raw = captured_error.lock().unwrap().to_lowercase();
    assert!(
        raw.contains("authorization: basic "),
        "basic auth header missing"
    );
    assert!(!error.contains("secret-token"));
}
