//! Step 7 tests: interactive PreToolUse questions/plan approval, validation,
//! permission-flow review regressions, and automation serialization.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use crc_backend::{
    build_local_router, build_remote_router, new_state_with, open_persistent_state, Config,
    PromptSubmissionRequest, PromptSubmitOutcome, PromptSubmitter,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tower::ServiceExt;

const LOOPBACK: &str = "127.0.0.1:50000";

#[tokio::test]
async fn permission_request_hook_ignores_ask_user_question_and_exit_plan_mode() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    for (tool, input) in [
        (
            "AskUserQuestion",
            json!({"questions":[{"question":"Q?","header":"H","options":[{"label":"A","description":""}],"multiSelect":false}]}),
        ),
        ("ExitPlanMode", json!({"plan":"# Mock plan"})),
    ] {
        let (status, body) = hook(
            &router,
            "session-1",
            "PermissionRequest",
            json!({"tool_name": tool, "tool_input": input, "tool_use_id": format!("call-{tool}")}),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "tool {tool}");
        assert!(body.is_null());
    }
    let (_, pending) = send_json(
        &router,
        Method::GET,
        "/api/v1/interactions?status=pending",
        None,
    )
    .await;
    assert!(pending["interactions"].as_array().unwrap().is_empty());
    let (_, sessions) = send_json(&router, Method::GET, "/api/v1/sessions", None).await;
    assert!(sessions["sessions"].as_array().unwrap().is_empty());
}

struct NoopSubmitter;

impl PromptSubmitter for NoopSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>,
    > {
        Box::pin(async { Err("unused".to_string()) })
    }
}

struct ImmediateSubmitter;

impl PromptSubmitter for ImmediateSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>,
    > {
        Box::pin(async {
            Ok(PromptSubmitOutcome::Submitted {
                detail: Some("ok".to_string()),
            })
        })
    }
}

fn temp_db_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("crc-step7-tests");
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

fn config() -> Config {
    Config {
        interaction_ttl_ms: 5000,
        ..Config::default()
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

fn hook_payload(session_id: &str, event: &str, extra: Value) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "cwd": "C:\\\\work\\\\step7-project",
        "transcript_path": "C:\\\\work\\\\step7-project\\\\transcript.jsonl",
        "hook_event_name": event,
    });
    if let Some(extra_obj) = extra.as_object() {
        for (key, value) in extra_obj {
            payload[key] = value.clone();
        }
    }
    payload
}

async fn hook(router: &Router, session_id: &str, event: &str, extra: Value) -> (StatusCode, Value) {
    let payload = hook_payload(session_id, event, extra);
    send_json(router, Method::POST, "/api/v1/hooks/ingest", Some(&payload)).await
}

async fn wait_pending(router: &Router, session_id: &str) -> Value {
    for _ in 0..200 {
        let (status, body) = send_json(
            router,
            Method::GET,
            "/api/v1/interactions?status=pending",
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

struct Waiter {
    task: tokio::task::JoinHandle<(StatusCode, Value)>,
}

fn start_wait(router: &Router, payload: &Value) -> Waiter {
    let router = router.clone();
    let payload = payload.clone();
    let task = tokio::spawn(async move {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/hooks/ingest?wait=1")
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap();
        let mut req = req;
        req.extensions_mut()
            .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
        let res = router.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    });
    Waiter { task }
}

async fn finish_wait(waiter: Waiter) -> (StatusCode, Value) {
    tokio::time::timeout(Duration::from_secs(2), waiter.task)
        .await
        .expect("wait hook should finish")
        .unwrap()
}

fn question_input() -> Value {
    json!({
        "questions": [
            {
                "question": "Which framework?",
                "header": "Framework",
                "options": [
                    {"label": "React", "description": "React app"},
                    {"label": "Vue", "description": "Vue app"}
                ],
                "multiSelect": false
            },
            {
                "question": "Pick features",
                "header": "Features",
                "options": [
                    {"label": "Tests", "description": "Automated tests"},
                    {"label": "Docs", "description": "Documentation"}
                ],
                "multiSelect": true
            }
        ],
        "metadata": {"source": "step7-test"},
        "customField": [1, 2, 3]
    })
}

#[tokio::test]
async fn question_pre_tool_use_answer_returns_updated_input_and_validates_payload() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-question";
    hook(&router, sid, "SessionStart", json!({})).await;

    let payload = hook_payload(
        sid,
        "PreToolUse",
        json!({
            "tool_name": "AskUserQuestion",
            "tool_use_id": "tool-question-1",
            "tool_input": question_input()
        }),
    );
    let waiter = start_wait(&router, &payload);
    let interaction = wait_pending(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();
    assert_eq!(interaction["kind"], "question");
    assert_eq!(interaction["tool_name"], "AskUserQuestion");

    let (_, session) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}"),
        None,
    )
    .await;
    assert_eq!(session["session"]["state"], "WAITING_FOR_USER_INPUT");
    assert_eq!(
        session["session"]["pending_interaction"]["kind"],
        "question"
    );

    // Wrong session is rejected before any answer shape validation.
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "answer",
            "session_id": "other-session",
            "answers": {"Which framework?": "React", "Pick features": "Tests"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "session_mismatch");

    // Permission actions and malformed answers are rejected.
    for (body_value, expected_error) in [
        (
            json!({"action": "approve", "session_id": sid}),
            "invalid_action",
        ),
        (
            json!({"action": "answer", "session_id": sid}),
            "missing_answers",
        ),
        (
            json!({"action": "answer", "session_id": sid, "answers": {"Which framework?": "React"}}),
            "invalid_answers",
        ),
        (
            json!({"action": "answer", "session_id": sid, "answers": {"Which framework?": "React", "Pick features": "  "}}),
            "invalid_answers",
        ),
        (
            json!({"action": "answer", "session_id": sid, "answers": {"Which framework?": "React", "Pick features": "Tests", "Extra": "x"}}),
            "invalid_answers",
        ),
        (
            json!({"action": "answer", "session_id": sid, "message": "no", "answers": {"Which framework?": "React", "Pick features": "Tests"}}),
            "invalid_message",
        ),
    ] {
        let (status, body) = send_json(
            &router,
            Method::POST,
            &format!("/api/v1/interactions/{id}/respond"),
            Some(&body_value),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body_value} response={body}"
        );
        assert_eq!(body["error"], expected_error, "body={body_value}");
    }

    let expected_answers = json!({
        "Which framework?": "React",
        "Pick features": "Tests, Docs"
    });
    let (status, resolved) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "answer",
            "session_id": sid,
            "answers": {"Which framework?": "React", "Pick features": ["Tests", "Docs"]}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "response={resolved}");
    assert_eq!(resolved["interaction"]["status"], "APPROVED");

    let (hook_status, hook_response) = finish_wait(waiter).await;
    assert_eq!(hook_status, StatusCode::OK);
    let output = &hook_response["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "PreToolUse");
    assert_eq!(output["permissionDecision"], "allow");
    assert_eq!(
        output["updatedInput"]["questions"],
        question_input()["questions"]
    );
    assert_eq!(
        output["updatedInput"]["metadata"],
        json!({"source": "step7-test"})
    );
    assert_eq!(output["updatedInput"]["customField"], json!([1, 2, 3]));
    assert_eq!(output["updatedInput"]["answers"], expected_answers);
    assert!(output.get("updatedPermissions").is_none());

    let (_, session) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}"),
        None,
    )
    .await;
    assert_eq!(session["session"]["state"], "RUNNING");
    assert!(session["session"]["pending_interaction"].is_null());

    // Duplicate answer is rejected and does not mutate the resolved interaction.
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "answer",
            "session_id": sid,
            "answers": expected_answers
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "interaction_not_pending");
}

#[tokio::test]
async fn invalid_question_hook_payload_does_not_create_interaction() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-bad-question";
    hook(&router, sid, "SessionStart", json!({})).await;

    let payload = hook_payload(
        sid,
        "PreToolUse",
        json!({
            "tool_name": "AskUserQuestion",
            "tool_use_id": "tool-question-bad",
            "tool_input": {"questions": []}
        }),
    );
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v1/hooks/ingest?wait=1",
        Some(&payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert!(body.get("hookSpecificOutput").is_none());

    let (_, pending) = send_json(
        &router,
        Method::GET,
        "/api/v1/interactions?status=pending",
        None,
    )
    .await;
    assert_eq!(pending["interactions"], json!([]));
}

#[tokio::test]
async fn plan_pre_tool_use_approve_and_reject_shapes() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-plan";
    hook(&router, sid, "SessionStart", json!({})).await;

    let plan_input = json!({
        "plan": "# Step 7 plan\n\n- Harden UIA\n- Add tests",
        "planFilePath": "C:\\\\work\\\\step7-project\\\\.claude\\\\plans\\\\plan.md"
    });
    let payload = hook_payload(
        sid,
        "PreToolUse",
        json!({
            "tool_name": "ExitPlanMode",
            "tool_use_id": "tool-plan-1",
            "tool_input": plan_input
        }),
    );
    let waiter = start_wait(&router, &payload);
    let interaction = wait_pending(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();
    assert_eq!(interaction["kind"], "plan");
    assert_eq!(interaction["tool_name"], "ExitPlanMode");
    let (_, session) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}"),
        None,
    )
    .await;
    assert_eq!(session["session"]["state"], "WAITING_FOR_PLAN_APPROVAL");

    // Invalid actions/fields for plan interactions.
    for (body_value, expected_error) in [
        (
            json!({"action": "answer", "session_id": sid, "answers": {}}),
            "invalid_action",
        ),
        (
            json!({"action": "approve", "session_id": sid, "answers": {"a": "b"}}),
            "invalid_answers",
        ),
        (
            json!({"action": "approve", "session_id": sid, "message": "not allowed"}),
            "invalid_message",
        ),
    ] {
        let (status, body) = send_json(
            &router,
            Method::POST,
            &format!("/api/v1/interactions/{id}/respond"),
            Some(&body_value),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body_value} response={body}"
        );
        assert_eq!(body["error"], expected_error, "body={body_value}");
    }

    let (status, _) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({"action": "approve", "session_id": sid})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (hook_status, hook_response) = finish_wait(waiter).await;
    assert_eq!(hook_status, StatusCode::OK);
    assert_eq!(
        hook_response,
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "allow",
                "updatedInput": plan_input
            }
        })
    );
    assert!(hook_response["hookSpecificOutput"]
        .get("updatedPermissions")
        .is_none());

    // Second plan request rejected with explanation.
    let payload = hook_payload(
        sid,
        "PreToolUse",
        json!({
            "tool_name": "ExitPlanMode",
            "tool_use_id": "tool-plan-2",
            "tool_input": {"plan": "Second plan", "planFilePath": "plan2.md"}
        }),
    );
    let waiter = start_wait(&router, &payload);
    let interaction = wait_pending(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();
    let (status, resolved) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "reject",
            "session_id": sid,
            "message": "not on this branch"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved["interaction"]["status"], "REJECTED");
    let (hook_status, hook_response) = finish_wait(waiter).await;
    assert_eq!(hook_status, StatusCode::OK);
    assert_eq!(
        hook_response,
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": "not on this branch"
            }
        })
    );

    // Third plan request revised with required feedback.
    let payload = hook_payload(
        sid,
        "PreToolUse",
        json!({
            "tool_name": "ExitPlanMode",
            "tool_use_id": "tool-plan-3",
            "tool_input": {"plan": "Third plan", "planFilePath": "plan3.md"}
        }),
    );
    let waiter = start_wait(&router, &payload);
    let interaction = wait_pending(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "revise",
            "session_id": sid,
            "message": "   "
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "missing_message");
    let (status, resolved) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "revise",
            "session_id": sid,
            "message": "Add archive verification"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved["interaction"]["status"], "REJECTED");
    assert_eq!(
        resolved["interaction"]["decision_message"],
        "Add archive verification"
    );
    let (hook_status, hook_response) = finish_wait(waiter).await;
    assert_eq!(hook_status, StatusCode::OK);
    assert_eq!(
        hook_response,
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": "Add archive verification"
            }
        })
    );
}

#[tokio::test]
async fn permission_rejects_revise_action() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-permission-revise";
    hook(&router, sid, "SessionStart", json!({})).await;
    let payload = hook_payload(
        sid,
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo ok"}
        }),
    );
    let waiter = start_wait(&router, &payload);
    let interaction = wait_pending(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "revise",
            "session_id": sid,
            "message": "change it"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_action");
    let (status, _) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({"action": "approve", "session_id": sid})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let _ = finish_wait(waiter).await;
}

#[tokio::test]
async fn expired_interactive_requests_fall_back_and_permission_rejects_answers() {
    let cfg = Config {
        interaction_ttl_ms: 60,
        ..Config::default()
    };
    let (state, _rx) = new_state_with(cfg, Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-expire";
    hook(&router, sid, "SessionStart", json!({})).await;

    // Permission interactions must reject the answers field.
    let permission = hook_payload(
        sid,
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo ok"},
            "permission_suggestions": [],
            "prompt_id": "perm-1"
        }),
    );
    let (status, body) = send_json(
        &router,
        Method::POST,
        "/api/v1/hooks/ingest",
        Some(&permission),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = body["interaction_id"].as_str().unwrap().to_string();
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({
            "action": "approve",
            "session_id": sid,
            "answers": {"a": "b"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_answers");

    // Question request expires; late answer returns 410 and blocking hook gets 204.
    let question = hook_payload(
        sid,
        "PreToolUse",
        json!({
            "tool_name": "AskUserQuestion",
            "tool_use_id": "tool-question-expire",
            "tool_input": question_input()
        }),
    );
    let waiter = start_wait(&router, &question);
    let interaction = wait_pending(&router, sid).await;
    let qid = interaction["id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (hook_status, hook_response) = finish_wait(waiter).await;
    assert_eq!(hook_status, StatusCode::NO_CONTENT);
    assert_eq!(hook_response, Value::Null);
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{qid}/respond"),
        Some(&json!({
            "action": "answer",
            "session_id": sid,
            "answers": {"Which framework?": "React", "Pick features": "Tests"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["error"], "interaction_expired");
}

async fn wait_for_prompt(router: &Router, prompt_id: &str, expected: &str) -> Value {
    for _ in 0..300 {
        let (status, body) = send_json(
            router,
            Method::GET,
            &format!("/api/v1/prompts/{prompt_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        if body["prompt"]["status"] == expected {
            return body["prompt"].clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("prompt did not reach {expected}");
}

async fn pair_device(local: &Router, remote: &Router, name: &str) -> (String, String) {
    let (status, challenge) =
        send_json(local, Method::POST, "/api/v1/pairing/challenges", None).await;
    assert_eq!(status, StatusCode::OK);
    let code = challenge["code"].as_str().unwrap().to_string();
    let (status, paired) = send_json(
        remote,
        Method::POST,
        "/api/v1/pair/complete",
        Some(&json!({"code": code, "device_name": name})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    (
        paired["device_id"].as_str().unwrap().to_string(),
        paired["token"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn revoked_device_token_stays_invalid_after_restart() {
    let path = temp_db_path("revocation");
    let cfg = config();
    let (state1, _rx1) = open_persistent_state(cfg.clone(), Arc::new(NoopSubmitter), &path)
        .await
        .unwrap();
    let local1 = build_local_router(state1.clone());
    let remote1 = build_remote_router(state1.clone());
    let (device_id, token) = pair_device(&local1, &remote1, "Revoked phone").await;
    let bearer = format!("Bearer {token}");
    let mut req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/sessions")
        .header("authorization", &bearer)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
    let res = remote1.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let (status, _) = send_json(
        &local1,
        Method::DELETE,
        &format!("/api/v1/devices/{device_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let mut req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/sessions")
        .header("authorization", &bearer)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
    let res = remote1.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    drop(local1);
    drop(remote1);
    drop(state1);

    // Reopen the same SQLite file: the revoked token must not be resurrected.
    let (state2, _rx2) = open_persistent_state(cfg, Arc::new(NoopSubmitter), &path)
        .await
        .unwrap();
    let remote2 = build_remote_router(state2.clone());
    let mut req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/sessions")
        .header("authorization", &bearer)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(LOOPBACK.parse::<SocketAddr>().unwrap()));
    let res = remote2.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    cleanup_db(&path);
}

#[tokio::test]
async fn confirmed_prompt_survives_restart() {
    let path = temp_db_path("confirmed");
    let cfg = config();
    let (state1, _rx1) = open_persistent_state(cfg.clone(), Arc::new(ImmediateSubmitter), &path)
        .await
        .unwrap();
    let local1 = build_local_router(state1.clone());
    let sid = "session-confirm";
    hook(&local1, sid, "SessionStart", json!({})).await;
    let (status, body) = send_json(
        &local1,
        Method::POST,
        &format!("/api/v1/sessions/{sid}/prompts"),
        Some(&json!({
            "prompt": "persist confirmation",
            "client_request_id": "client-confirm-1"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let prompt_id = body["prompt"]["id"].as_str().unwrap().to_string();
    wait_for_prompt(&local1, &prompt_id, "SUBMITTED").await;
    let (status, _) = hook(
        &local1,
        sid,
        "UserPromptSubmit",
        json!({"prompt": "persist confirmation", "prompt_id": "hook-p1"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let confirmed = wait_for_prompt(&local1, &prompt_id, "CONFIRMED").await;
    assert!(confirmed["confirmed_at"].as_u64().is_some());

    drop(local1);
    drop(state1);

    let (state2, _rx2) = open_persistent_state(cfg, Arc::new(NoopSubmitter), &path)
        .await
        .unwrap();
    let local2 = build_local_router(state2.clone());
    let (status, body) = send_json(
        &local2,
        Method::GET,
        &format!("/api/v1/prompts/{prompt_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["prompt"]["status"], "CONFIRMED");
    assert!(body["prompt"]["confirmed_at"].as_u64().is_some());
    cleanup_db(&path);
}

#[tokio::test]
async fn stop_and_session_end_cancel_pending_interactions() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let sid = "session-cancel";
    hook(&router, sid, "SessionStart", json!({})).await;
    let payload = hook_payload(
        sid,
        "PermissionRequest",
        json!({
            "tool_name": "Bash",
            "tool_input": {"command": "echo cancel"},
            "permission_suggestions": [],
            "prompt_id": "cancel-p1"
        }),
    );
    let waiter = start_wait(&router, &payload);
    let interaction = wait_pending(&router, sid).await;
    let id = interaction["id"].as_str().unwrap().to_string();

    hook(&router, sid, "Stop", json!({"stop_hook_active": false})).await;
    let (status, body) = finish_wait(waiter).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(body, Value::Null);

    let (_, pending) = send_json(
        &router,
        Method::GET,
        "/api/v1/interactions?status=pending",
        None,
    )
    .await;
    assert_eq!(pending["interactions"], json!([]));
    let (status, body) = send_json(
        &router,
        Method::POST,
        &format!("/api/v1/interactions/{id}/respond"),
        Some(&json!({"action": "approve", "session_id": sid})),
    )
    .await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["error"], "interaction_expired");
    let (_, session) = send_json(
        &router,
        Method::GET,
        &format!("/api/v1/sessions/{sid}"),
        None,
    )
    .await;
    assert!(session["session"]["pending_interaction"].is_null());
}

#[tokio::test]
async fn hook_field_validation_rejects_oversized_and_unsafe_values() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let router = build_local_router(state);
    let base = json!({
        "session_id": "session-limits",
        "cwd": "C:\\\\work\\\\step7-project",
        "transcript_path": "C:\\\\work\\\\step7-project\\\\t.jsonl",
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": {"command": "echo ok"}
    });
    for (field, value) in [
        ("session_id", json!("x".repeat(129))),
        ("session_id", json!("bad\u{0007}id")),
        ("hook_event_name", json!("x".repeat(65))),
        ("cwd", json!("x".repeat(4097))),
        ("transcript_path", json!("x".repeat(4097))),
        ("tool_name", json!("Bash --secret text")),
        ("tool_name", json!("x".repeat(129))),
        ("tool_name", json!("Bash\n")),
    ] {
        let mut payload = base.clone();
        payload[field] = value;
        let (status, _) = send_json(
            &router,
            Method::POST,
            "/api/v1/hooks/ingest",
            Some(&payload),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "field {field}");
    }
}

#[tokio::test]
async fn concurrent_pairing_burst_is_rate_limited_atomically() {
    let cfg = Config {
        pairing_rate_limit_attempts: 3,
        pairing_rate_limit_window_ms: 60_000,
        pairing_global_rate_limit_attempts: 100,
        ..Config::default()
    };
    let (state, _rx) = new_state_with(cfg, Arc::new(NoopSubmitter));
    let router = build_remote_router(state);
    let mut handles = Vec::new();
    for index in 0..12 {
        let router = router.clone();
        handles.push(tokio::spawn(async move {
            let code = format!("BAD{index:05}");
            let (status, _) = send_json(
                &router,
                Method::POST,
                "/api/v1/pair/complete",
                Some(&json!({"code": code, "device_name": "Burst phone"})),
            )
            .await;
            status
        }));
    }
    let mut bad_requests = 0;
    let mut limited = 0;
    for handle in handles {
        match handle.await.unwrap() {
            StatusCode::BAD_REQUEST => bad_requests += 1,
            StatusCode::TOO_MANY_REQUESTS => limited += 1,
            other => panic!("unexpected status {other}"),
        }
    }
    assert_eq!(bad_requests, 3);
    assert_eq!(limited, 9);
}

#[tokio::test]
async fn cross_origin_browser_requests_are_rejected() {
    let (state, _rx) = new_state_with(config(), Arc::new(NoopSubmitter));
    let local = build_local_router(state.clone());
    let remote = build_remote_router(state);

    async fn request_status(
        router: &Router,
        method: Method,
        uri: &str,
        host: &str,
        origin: &str,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", host)
            .header("origin", origin)
            .header("content-type", "application/json")
            .body(Body::empty())
            .unwrap();
        let res = router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    let (status, body) = request_status(
        &local,
        Method::POST,
        "/api/v1/notifications/test",
        "127.0.0.1:8787",
        "https://evil.example",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden_origin");

    // Same-origin browser requests pass the origin guard (then hit provider-not-configured).
    let (status, body) = request_status(
        &local,
        Method::POST,
        "/api/v1/notifications/test",
        "127.0.0.1:8787",
        "http://127.0.0.1:8787",
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "provider_not_configured");

    let (status, body) = request_status(
        &local,
        Method::GET,
        "/api/v1/ws",
        "127.0.0.1:8787",
        "https://evil.example",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden_origin");

    let (status, body) = request_status(
        &remote,
        Method::POST,
        "/api/v1/pair/complete",
        "203.0.113.10:8787",
        "https://evil.example",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden_origin");
}
