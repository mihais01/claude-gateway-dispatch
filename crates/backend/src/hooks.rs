//! Hook ingestion: non-blocking lifecycle events and blocking permission interactions.

use crate::interactions::{
    await_interaction_decision, cancel_session_pending_interactions, permission_hook_payload,
    pre_tool_use_hook_payload, question_prompts, register_interaction,
};
use crate::model::*;
use crate::notifications::{notify_for_event, notify_permission_requested};
use crate::prompts::confirm_prompt_from_hook;
use crate::state::*;
use crate::titles::{
    announce_session_title_change, is_local_transcript_path, resolve_desktop_title,
};
use axum::{
    extract::{ConnectInfo, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Deserialize, Default)]
pub(crate) struct IngestQuery {
    pub wait: Option<String>,
}

fn is_truthy(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

fn valid_hook_text(value: &str, max_chars: usize, allow_whitespace: bool) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
        && (allow_whitespace || !value.chars().any(char::is_whitespace))
}

fn valid_tool_name(value: &str) -> bool {
    valid_hook_text(value, 128, false)
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// Builds a stable idempotency key from hook payload fields that carry a strong
/// identifier. Events without prompt_id/tool_use_id are never deduplicated.
fn hook_dedupe_key(payload: &Value, hook_event: &str, session_id: &str) -> Option<String> {
    let prompt_id = str_field(payload, "prompt_id");
    let tool_use_id = str_field(payload, "tool_use_id");
    if prompt_id.is_none() && tool_use_id.is_none() {
        return None;
    }
    let tool_input = payload
        .get("tool_input")
        .map(|value| value.to_string())
        .unwrap_or_default();
    let material = format!(
        "{hook_event}|{session_id}|{}|{}|{}|{}|{}|{}",
        prompt_id.unwrap_or(""),
        tool_use_id.unwrap_or(""),
        str_field(payload, "source").unwrap_or(""),
        str_field(payload, "reason").unwrap_or(""),
        str_field(payload, "tool_name").unwrap_or(""),
        tool_input
    );
    let digest = Sha256::digest(material.as_bytes());
    let mut key = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(key, "{byte:02x}");
    }
    Some(key)
}

fn set_session_state(session: &mut Session, next: SessionState, hook_event: &str) {
    let previous = session.state;
    if !previous.can_transition_to(next) {
        tracing::warn!(
            session_id = %session.id,
            ?previous,
            ?next,
            hook_event,
            "session state transition outside documented graph"
        );
    }
    session.state = next;
}

pub(crate) async fn ingest_hook(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<IngestQuery>,
    Json(payload): Json<Value>,
) -> Response {
    // Hook ingestion is a local-only interface: never reachable from the network.
    if !addr.ip().is_loopback() {
        return (StatusCode::FORBIDDEN, "hook ingest is loopback-only").into_response();
    }

    let Some(session_id) = str_field(&payload, "session_id").filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, "missing session_id").into_response();
    };
    if !valid_hook_text(session_id, 128, false) {
        return (StatusCode::BAD_REQUEST, "invalid session_id").into_response();
    }
    let Some(hook_event) = str_field(&payload, "hook_event_name").filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, "missing hook_event_name").into_response();
    };
    if !valid_hook_text(hook_event, 64, false) {
        return (StatusCode::BAD_REQUEST, "invalid hook_event_name").into_response();
    }
    let now = now_ms();
    let cwd = str_field(&payload, "cwd").unwrap_or("").to_string();
    if !cwd.is_empty() && !valid_hook_text(&cwd, 4096, true) {
        return (StatusCode::BAD_REQUEST, "invalid cwd").into_response();
    }
    let transcript_path = str_field(&payload, "transcript_path")
        .unwrap_or("")
        .to_string();
    if !transcript_path.is_empty()
        && (!valid_hook_text(&transcript_path, 4096, true)
            || !is_local_transcript_path(&transcript_path))
    {
        return (StatusCode::BAD_REQUEST, "invalid transcript_path").into_response();
    }
    if let Some(tool_name) = str_field(&payload, "tool_name") {
        if !valid_tool_name(tool_name) {
            return (StatusCode::BAD_REQUEST, "invalid tool_name").into_response();
        }
    }
    let session_id = session_id.to_string();
    let hook_event = hook_event.to_string();
    let wait_requested = is_truthy(query.wait.as_deref());
    let mut prompt_for_confirmation: Option<(String, Option<String>)> = None;

    let dedupe_key = hook_dedupe_key(&payload, &hook_event, &session_id);
    if let Some(key) = dedupe_key.as_deref() {
        if let Some(seq) = state.hook_dedupe_lookup(key).await {
            tracing::debug!(%session_id, %hook_event, seq, "duplicate hook payload ignored");
            return (
                StatusCode::OK,
                Json(json!({ "ok": true, "duplicate": true, "seq": seq })),
            )
                .into_response();
        }
    }

    // AskUserQuestion/ExitPlanMode permission requests are handled by the exact
    // PreToolUse hook path. A PermissionRequest for either tool is a duplicate
    // (for example after a PreToolUse local fallback); never turn it into a
    // generic permission interaction with raw tool JSON.
    if hook_event == "PermissionRequest"
        && matches!(
            str_field(&payload, "tool_name"),
            Some("AskUserQuestion" | "ExitPlanMode")
        )
    {
        tracing::debug!(%session_id, "ignoring duplicate PermissionRequest for interactive PreToolUse tool");
        return StatusCode::NO_CONTENT.into_response();
    }

    let desktop_title = if transcript_path.is_empty() {
        None
    } else {
        let transcript_path = transcript_path.clone();
        let session_id = session_id.clone();
        tokio::task::spawn_blocking(move || resolve_desktop_title(&transcript_path, &session_id))
            .await
            .unwrap_or(None)
    };

    let mut new_interaction: Option<Interaction> = None;
    let mut title_changed = false;
    let seq: u64;
    let event: Event;
    let session_snapshot: Option<Session>;
    {
        let mut inner = state.inner.write().await;
        if !inner.sessions.contains_key(&session_id) {
            let project = project_name(&cwd);
            let title = desktop_title.clone().unwrap_or_else(|| project.clone());
            inner.sessions.insert(
                session_id.clone(),
                Session {
                    id: session_id.clone(),
                    title,
                    project,
                    cwd: cwd.clone(),
                    state: SessionState::Starting,
                    created_at: now,
                    last_activity: now,
                    last_prompt: String::new(),
                    last_assistant: String::new(),
                    current_tool: None,
                    pending_interaction: None,
                    archived: false,
                    transcript_path: transcript_path.clone(),
                },
            );
        }
        seq = inner.seq + 1;
        inner.seq = seq;

        let kind: String;
        let summary: String;
        let mut detail: Option<Value> = None;

        {
            let session = inner
                .sessions
                .get_mut(&session_id)
                .expect("session inserted above");
            session.last_activity = now;
            if !cwd.is_empty() && session.cwd.is_empty() {
                session.cwd = cwd.clone();
            }
            if !transcript_path.is_empty() {
                session.transcript_path = transcript_path.clone();
            }
            if let Some(title) = &desktop_title {
                if session.title != *title {
                    title_changed = true;
                    session.title = title.clone();
                }
            }

            match hook_event.as_str() {
                "SessionStart" => {
                    let source = str_field(&payload, "source").unwrap_or("unknown");
                    set_session_state(session, SessionState::Idle, &hook_event);
                    kind = "SessionStarted".into();
                    summary = format!("Session started ({source})");
                    detail = Some(json!({ "source": source }));
                }
                "UserPromptSubmit" => {
                    let prompt = str_field(&payload, "prompt").unwrap_or("");
                    set_session_state(session, SessionState::Running, &hook_event);
                    session.last_prompt = prompt.to_string();
                    session.last_assistant.clear();
                    session.current_tool = None;
                    session.pending_interaction = None;
                    if desktop_title.is_none()
                        && (session.title == session.project || session.title.is_empty())
                    {
                        let title = preview(prompt, 60);
                        if !title.is_empty() {
                            session.title = title;
                        }
                    }
                    kind = "PromptSubmitted".into();
                    summary = preview(prompt, 140);
                    detail = Some(json!({
                        "prompt_id": str_field(&payload, "prompt_id"),
                        "permission_mode": str_field(&payload, "permission_mode"),
                    }));
                    prompt_for_confirmation = Some((
                        prompt.to_string(),
                        str_field(&payload, "prompt_id").map(str::to_string),
                    ));
                }
                "PreToolUse" => {
                    let tool = str_field(&payload, "tool_name").unwrap_or("unknown");
                    let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
                    let sum = tool_summary(tool, &input);
                    let interactive_kind = match tool {
                        "AskUserQuestion"
                            if input.is_object() && question_prompts(&input).is_ok() =>
                        {
                            Some((
                                "question",
                                "QuestionRequested",
                                SessionState::WaitingForUserInput,
                            ))
                        }
                        "ExitPlanMode" if input.is_object() => Some((
                            "plan",
                            "PlanApprovalRequested",
                            SessionState::WaitingForPlanApproval,
                        )),
                        _ => None,
                    };
                    if let Some((interaction_kind, event_kind, next_state)) = interactive_kind {
                        let interaction_id = Uuid::new_v4().to_string();
                        let expires_at = now + state.config.interaction_ttl_ms;
                        set_session_state(session, next_state, &hook_event);
                        session.current_tool = Some(tool.to_string());
                        session.pending_interaction = Some(PendingInteraction {
                            id: interaction_id.clone(),
                            kind: interaction_kind.into(),
                            tool_name: tool.to_string(),
                            summary: sum.clone(),
                            created_at: now,
                            expires_at,
                        });
                        new_interaction = Some(Interaction {
                            id: interaction_id.clone(),
                            session_id: session_id.clone(),
                            project: session.project.clone(),
                            session_title: session.title.clone(),
                            kind: interaction_kind.into(),
                            tool_name: tool.to_string(),
                            tool_input: input.clone(),
                            permission_suggestions: None,
                            summary: sum.clone(),
                            created_at: now,
                            expires_at,
                            status: InteractionStatus::Pending,
                            resolved_at: None,
                            resolved_by: None,
                            resolved_by_name: None,
                            decision_message: None,
                        });
                        kind = event_kind.into();
                        summary = sum;
                        detail = Some(json!({
                            "interaction_id": interaction_id,
                            "kind": interaction_kind,
                            "tool": tool,
                            "session_id": session_id,
                            "input": input,
                            "expires_at": expires_at,
                        }));
                    } else {
                        set_session_state(session, SessionState::Running, &hook_event);
                        session.current_tool = Some(tool.to_string());
                        kind = "ToolExecutionStarted".into();
                        summary = sum;
                        detail = Some(json!({
                            "tool": tool,
                            "tool_use_id": str_field(&payload, "tool_use_id"),
                            "input": input,
                        }));
                    }
                }
                "PostToolUse" => {
                    let tool = str_field(&payload, "tool_name").unwrap_or("unknown");
                    let duration = payload.get("duration_ms").and_then(Value::as_u64);
                    set_session_state(session, SessionState::Running, &hook_event);
                    session.current_tool = None;
                    kind = "ToolExecutionCompleted".into();
                    summary = match duration {
                        Some(ms) => format!("{tool} completed in {ms} ms"),
                        None => format!("{tool} completed"),
                    };
                    detail = Some(json!({
                        "tool": tool,
                        "tool_use_id": str_field(&payload, "tool_use_id"),
                        "duration_ms": duration,
                        "response_preview": payload
                            .get("tool_response")
                            .map(|v| preview(&v.to_string(), 300)),
                    }));
                }
                "PostToolUseFailure" => {
                    let tool = str_field(&payload, "tool_name").unwrap_or("unknown");
                    let error = payload
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("tool execution failed");
                    set_session_state(session, SessionState::Running, &hook_event);
                    session.current_tool = None;
                    kind = "ToolExecutionFailed".into();
                    summary = format!("{tool} failed: {}", preview(error, 100));
                    detail = Some(json!({
                        "tool": tool,
                        "tool_use_id": str_field(&payload, "tool_use_id"),
                        "error": error,
                    }));
                }
                "PermissionRequest" => {
                    let tool = str_field(&payload, "tool_name").unwrap_or("unknown");
                    let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
                    let sum = tool_summary(tool, &input);
                    let interaction_id = Uuid::new_v4().to_string();
                    let expires_at = now + state.config.interaction_ttl_ms;
                    set_session_state(session, SessionState::WaitingForPermission, &hook_event);
                    session.pending_interaction = Some(PendingInteraction {
                        id: interaction_id.clone(),
                        kind: "permission".into(),
                        tool_name: tool.to_string(),
                        summary: sum.clone(),
                        created_at: now,
                        expires_at,
                    });
                    new_interaction = Some(Interaction {
                        id: interaction_id.clone(),
                        session_id: session_id.clone(),
                        project: session.project.clone(),
                        session_title: session.title.clone(),
                        kind: "permission".into(),
                        tool_name: tool.to_string(),
                        tool_input: input.clone(),
                        permission_suggestions: payload.get("permission_suggestions").cloned(),
                        summary: sum.clone(),
                        created_at: now,
                        expires_at,
                        status: InteractionStatus::Pending,
                        resolved_at: None,
                        resolved_by: None,
                        resolved_by_name: None,
                        decision_message: None,
                    });
                    kind = "PermissionRequested".into();
                    summary = sum;
                    detail = Some(json!({
                        "interaction_id": interaction_id,
                        "tool": tool,
                        "session_id": session_id,
                        "input": input,
                        "expires_at": expires_at,
                    }));
                }
                "Notification" => {
                    let message = str_field(&payload, "message").unwrap_or("Notification");
                    kind = "NotificationReceived".into();
                    summary = preview(message, 140);
                    detail = Some(json!({
                        "message": message,
                        "notification_type": str_field(&payload, "notification_type"),
                    }));
                }
                "Stop" => {
                    let message = str_field(&payload, "last_assistant_message").unwrap_or("");
                    set_session_state(session, SessionState::Completed, &hook_event);
                    session.current_tool = None;
                    session.pending_interaction = None;
                    session.last_assistant = message.to_string();
                    kind = "AssistantTurnCompleted".into();
                    summary = if message.is_empty() {
                        "Turn completed".into()
                    } else {
                        preview(message, 140)
                    };
                    detail = Some(json!({
                        "last_assistant_message": message,
                        "stop_hook_active": payload.get("stop_hook_active").cloned(),
                        "background_tasks": payload.get("background_tasks").cloned(),
                        "session_crons": payload.get("session_crons").cloned(),
                    }));
                }
                "StopFailure" => {
                    let error = str_field(&payload, "error")
                        .or_else(|| str_field(&payload, "reason"))
                        .unwrap_or("session stopped with an error");
                    set_session_state(session, SessionState::Failed, &hook_event);
                    session.current_tool = None;
                    session.pending_interaction = None;
                    kind = "SessionFailed".into();
                    summary = preview(error, 140);
                    detail = Some(json!({ "error": error }));
                }
                "TaskCompleted" => {
                    let task = str_field(&payload, "task_subject")
                        .or_else(|| {
                            payload
                                .get("task")
                                .and_then(|t| t.get("subject"))
                                .and_then(Value::as_str)
                        })
                        .unwrap_or("Task completed");
                    kind = "TaskCompleted".into();
                    summary = preview(task, 140);
                    detail = Some(json!({
                        "task_id": str_field(&payload, "task_id"),
                        "task_subject": task,
                    }));
                }
                "SubagentStart" => {
                    let agent = str_field(&payload, "agent_type").unwrap_or("subagent");
                    kind = "SubagentStarted".into();
                    summary = format!("Subagent started: {agent}");
                }
                "SubagentStop" => {
                    let agent = str_field(&payload, "agent_type").unwrap_or("subagent");
                    kind = "SubagentStopped".into();
                    summary = format!("Subagent stopped: {agent}");
                }
                "SessionEnd" => {
                    let reason = str_field(&payload, "reason").unwrap_or("unknown");
                    set_session_state(session, SessionState::Closed, &hook_event);
                    session.current_tool = None;
                    session.pending_interaction = None;
                    kind = "SessionEnded".into();
                    summary = format!("Session ended ({reason})");
                    detail = Some(json!({ "reason": reason }));
                }
                _ => {
                    if session.state == SessionState::Starting {
                        set_session_state(session, SessionState::Unknown, &hook_event);
                    }
                    kind = "HookReceived".into();
                    summary = hook_event.clone();
                }
            }
        }

        event = Event {
            seq,
            ts_ms: now,
            session_id: session_id.clone(),
            kind,
            summary,
            detail,
        };
        inner.events.push_back(event.clone());
        while inner.events.len() > MAX_EVENTS {
            inner.events.pop_front();
        }
        session_snapshot = inner.sessions.get(&session_id).cloned();
    }
    let changed_title = if title_changed {
        session_snapshot
            .as_ref()
            .map(|session| (session.id.clone(), session.title.clone()))
    } else {
        None
    };

    if let Some(session) = &session_snapshot {
        if let Err(error) = state.save_session(session).await {
            tracing::error!(error = %error, session_id = %session_id, "failed to persist session");
        }
    }
    if new_interaction.is_none()
        && matches!(
            hook_event.as_str(),
            "UserPromptSubmit" | "Stop" | "StopFailure" | "SessionEnd"
        )
    {
        cancel_session_pending_interactions(&state, &session_id, "session advanced or ended").await;
    }

    if let Some(interaction) = new_interaction {
        let interaction_id = interaction.id.clone();
        let expires_at = interaction.expires_at;
        let interaction_for_notify = interaction.clone();
        let rx = register_interaction(&state, interaction).await;
        state.publish_event(event).await;
        if let Some((id, title)) = &changed_title {
            announce_session_title_change(&state, id, title).await;
        }
        if let Some(key) = dedupe_key.as_deref() {
            state.hook_dedupe_record(key, seq).await;
        }
        if interaction_for_notify.kind == "permission" {
            notify_permission_requested(&state, session_snapshot.as_ref(), &interaction_for_notify)
                .await;
        }
        if wait_requested {
            match await_interaction_decision(&state, &interaction_id, expires_at, rx).await {
                Some(decision) => {
                    let payload = match interaction_for_notify.kind.as_str() {
                        "permission" => {
                            permission_hook_payload(decision.status, decision.message.as_deref())
                        }
                        _ => pre_tool_use_hook_payload(&interaction_for_notify, &decision),
                    };
                    match payload {
                        Some(payload) => (StatusCode::OK, Json(payload)).into_response(),
                        // Expired or otherwise unresolved: no stdout, let Claude Code use
                        // its normal local interaction flow.
                        None => StatusCode::NO_CONTENT.into_response(),
                    }
                }
                None => StatusCode::NO_CONTENT.into_response(),
            }
        } else {
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "seq": seq, "interaction_id": interaction_id })),
            )
                .into_response()
        }
    } else {
        let event_for_notify = event.clone();
        state.publish_event(event).await;
        if let Some((id, title)) = &changed_title {
            announce_session_title_change(&state, id, title).await;
        }
        if let Some(key) = dedupe_key.as_deref() {
            state.hook_dedupe_record(key, seq).await;
        }
        notify_for_event(&state, &event_for_notify).await;
        if let Some((prompt_text, prompt_id)) = prompt_for_confirmation {
            confirm_prompt_from_hook(&state, &session_id, &prompt_text, prompt_id.as_deref()).await;
        }
        (StatusCode::OK, Json(json!({ "ok": true, "seq": seq }))).into_response()
    }
}
