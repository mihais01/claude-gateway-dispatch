//! Pending permission interactions: registration, waiting, expiry, and resolution.

use crate::auth::AuthDevice;
use crate::model::*;
use crate::notifications::{cancel_permission_reminder, notify_interaction_expired};
use crate::state::{now_ms, preview, remaining_ms, AppState, InteractionDecision};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::watch;

pub const DEFAULT_DENY_MESSAGE: &str = "Rejected from Claude Remote Control";
const MAX_MESSAGE_CHARS: usize = 2000;
const MAX_INTERACTIONS: usize = 1000;

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn normalize_reject_message(message: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(raw) = message else { return Ok(None) };
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_MESSAGE_CHARS {
        return Err("message is too long");
    }
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

/// Inserts a new pending interaction and returns a receiver for its decision.
pub(crate) async fn register_interaction(
    state: &Arc<AppState>,
    interaction: Interaction,
) -> watch::Receiver<Option<InteractionDecision>> {
    let id = interaction.id.clone();
    let (tx, rx) = watch::channel(None);
    // Waiter is registered before the interaction is visible so a resolver
    // that runs immediately after insertion always finds the sender.
    state.waiters.lock().await.insert(id.clone(), tx);
    let stored = {
        let mut map = state.interactions.write().await;
        map.insert(id, interaction.clone());
        if map.len() > MAX_INTERACTIONS {
            let mut resolved: Vec<(u64, String)> = map
                .values()
                .filter(|i| i.status != InteractionStatus::Pending)
                .map(|i| (i.created_at, i.id.clone()))
                .collect();
            resolved.sort();
            let excess = map.len() - MAX_INTERACTIONS;
            for (_, old_id) in resolved.into_iter().take(excess) {
                map.remove(&old_id);
            }
        }
        interaction
    };
    if let Err(error) = state.save_interaction(&stored).await {
        tracing::error!(error = %error, interaction_id = %stored.id, "failed to persist interaction");
    }
    rx
}

async fn clear_session_pending(state: &Arc<AppState>, session_id: &str, interaction_id: &str) {
    let mut inner = state.inner.write().await;
    if let Some(session) = inner.sessions.get_mut(session_id) {
        if session
            .pending_interaction
            .as_ref()
            .is_some_and(|p| p.id == interaction_id)
        {
            session.pending_interaction = None;
            if matches!(
                session.state,
                SessionState::WaitingForPermission
                    | SessionState::WaitingForUserInput
                    | SessionState::WaitingForPlanApproval
            ) {
                session.state = SessionState::Running;
            }
        }
    }
}

async fn notify_waiter(state: &Arc<AppState>, interaction_id: &str, decision: InteractionDecision) {
    if let Some(tx) = state.waiters.lock().await.remove(interaction_id) {
        let _ = tx.send(Some(decision));
    }
}

/// Marks one interaction expired if its deadline has passed.
pub(crate) async fn expire_interaction(
    state: &Arc<AppState>,
    interaction_id: &str,
) -> Option<Interaction> {
    let now = now_ms();
    let updated = {
        let mut map = state.interactions.write().await;
        let interaction = map.get_mut(interaction_id)?;
        if interaction.status != InteractionStatus::Pending || interaction.expires_at > now {
            return None;
        }
        interaction.status = InteractionStatus::Expired;
        interaction.resolved_at = Some(now);
        interaction.clone()
    };
    notify_waiter(
        state,
        interaction_id,
        InteractionDecision {
            status: InteractionStatus::Expired,
            message: None,
            answers: None,
        },
    )
    .await;
    if let Err(error) = state.save_interaction(&updated).await {
        tracing::error!(error = %error, interaction_id = %updated.id, "failed to persist expired interaction");
    }
    clear_session_pending(state, &updated.session_id, interaction_id).await;
    state
        .audit(
            "interaction.expired",
            None,
            Some(&updated.session_id),
            Some(&updated.id),
            None,
            Some(json!({ "tool": updated.tool_name, "kind": updated.kind })),
        )
        .await;
    let expired_label = match updated.kind.as_str() {
        "question" => "Question request expired",
        "plan" => "Plan approval expired",
        _ => "Permission request expired",
    };
    let _ = state
        .emit(
            &updated.session_id,
            "InteractionExpired",
            format!("{expired_label}: {}", preview(&updated.summary, 120)),
            Some(json!({
                "interaction_id": updated.id,
                "kind": updated.kind,
                "tool": updated.tool_name,
                "session_id": updated.session_id,
                "expires_at": updated.expires_at,
            })),
        )
        .await;
    cancel_permission_reminder(state, interaction_id).await;
    notify_interaction_expired(state, &updated).await;
    Some(updated)
}

/// Expires all overdue pending interactions (called lazily and by the background ticker).
pub async fn expire_interactions(state: &Arc<AppState>) -> Vec<Interaction> {
    let now = now_ms();
    let overdue: Vec<String> = {
        let map = state.interactions.read().await;
        map.values()
            .filter(|i| i.status == InteractionStatus::Pending && i.expires_at <= now)
            .map(|i| i.id.clone())
            .collect()
    };
    let mut expired = Vec::new();
    for id in overdue {
        if let Some(interaction) = expire_interaction(state, &id).await {
            expired.push(interaction);
        }
    }
    expired
}

/// Waits for a decision until the interaction deadline. Returns `None` on expiry
/// or if the waiter channel closes.
pub(crate) async fn await_interaction_decision(
    state: &Arc<AppState>,
    interaction_id: &str,
    expires_at: u64,
    mut rx: watch::Receiver<Option<InteractionDecision>>,
) -> Option<InteractionDecision> {
    let wait_for = remaining_ms(expires_at, now_ms());
    let result = tokio::time::timeout(wait_for, async {
        loop {
            if let Some(decision) = rx.borrow_and_update().clone() {
                break Some(decision);
            }
            if rx.changed().await.is_err() {
                break None;
            }
        }
    })
    .await;
    match result {
        Ok(Some(decision)) => Some(decision),
        Ok(None) => None,
        Err(_) => {
            expire_interaction(state, interaction_id).await;
            None
        }
    }
}

/// Builds the exact hook stdout payload for a resolved permission decision.
/// Approval never includes persistent permission updates or input rewrites.
pub(crate) fn permission_hook_payload(
    status: InteractionStatus,
    message: Option<&str>,
) -> Option<Value> {
    match status {
        InteractionStatus::Approved => Some(json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": {
                    "behavior": "allow"
                }
            }
        })),
        InteractionStatus::Rejected => {
            let message = message
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .unwrap_or(DEFAULT_DENY_MESSAGE);
            Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest",
                    "decision": {
                        "behavior": "deny",
                        "message": message
                    }
                }
            }))
        }
        _ => None,
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct InteractionsQuery {
    pub status: Option<String>,
}

pub(crate) async fn list_interactions(
    State(state): State<Arc<AppState>>,
    Query(query): Query<InteractionsQuery>,
) -> Response {
    expire_interactions(&state).await;
    let filter = query.status.as_deref().unwrap_or("all");
    if !matches!(filter, "all" | "pending" | "resolved") {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_filter",
            "status must be all, pending, or resolved",
        );
    }
    let map = state.interactions.read().await;
    let mut list: Vec<Interaction> = map
        .values()
        .filter(|i| match filter {
            "pending" => i.status == InteractionStatus::Pending,
            "resolved" => i.status != InteractionStatus::Pending,
            _ => true,
        })
        .cloned()
        .collect();
    drop(map);
    list.sort_by_key(|i| std::cmp::Reverse(i.created_at));
    list.truncate(100);
    Json(json!({ "interactions": list })).into_response()
}

pub(crate) async fn get_interaction(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    expire_interaction(&state, &id).await;
    let map = state.interactions.read().await;
    match map.get(&id) {
        Some(interaction) => Json(json!({ "interaction": interaction })).into_response(),
        None => error_response(
            StatusCode::NOT_FOUND,
            "interaction_not_found",
            "interaction not found",
        ),
    }
}

const MAX_QUESTION_COUNT: usize = 50;
const MAX_QUESTION_CHARS: usize = 2000;
const MAX_ANSWER_CHARS: usize = 4000;

/// Extracts and validates the question keys from an `AskUserQuestion` tool input.
pub(crate) fn question_prompts(tool_input: &Value) -> Result<Vec<String>, String> {
    let questions = tool_input
        .get("questions")
        .and_then(Value::as_array)
        .ok_or_else(|| "question request must contain a questions array".to_string())?;
    if questions.is_empty() || questions.len() > MAX_QUESTION_COUNT {
        return Err("questions must contain between 1 and 50 entries".to_string());
    }
    let mut prompts: Vec<String> = Vec::with_capacity(questions.len());
    for item in questions {
        let text = item
            .get("question")
            .and_then(Value::as_str)
            .ok_or_else(|| "each question must have text".to_string())?;
        if text.trim().is_empty() || text.chars().count() > MAX_QUESTION_CHARS {
            return Err("question text is missing or too long".to_string());
        }
        if prompts.iter().any(|existing| existing == text) {
            return Err("duplicate question text".to_string());
        }
        prompts.push(text.to_string());
    }
    Ok(prompts)
}

/// Validates remote question answers against the stored question payload.
pub(crate) fn validate_question_answers(
    tool_input: &Value,
    answers: &Value,
) -> Result<Value, String> {
    let prompts = question_prompts(tool_input)?;
    let map = answers
        .as_object()
        .ok_or_else(|| "answers must be an object".to_string())?;
    if map.len() != prompts.len() {
        return Err("answers must include exactly one answer per question".to_string());
    }
    if map.keys().any(|key| !prompts.contains(key)) {
        return Err("answers contain an unknown question".to_string());
    }
    let mut normalized = serde_json::Map::new();
    for prompt in &prompts {
        let answer = map
            .get(prompt)
            .ok_or_else(|| "missing answer for question".to_string())?;
        let text = match answer {
            Value::String(value) => value.trim().to_string(),
            Value::Array(items) => {
                let mut parts: Vec<&str> = Vec::with_capacity(items.len());
                for item in items {
                    let part = item
                        .as_str()
                        .ok_or_else(|| "answers arrays must contain strings".to_string())?
                        .trim();
                    if part.is_empty() {
                        return Err("answers must not be empty".to_string());
                    }
                    parts.push(part);
                }
                parts.join(", ")
            }
            _ => return Err("answers must be strings or string arrays".to_string()),
        };
        if text.is_empty() {
            return Err("answers must not be empty".to_string());
        }
        if text.chars().count() > MAX_ANSWER_CHARS {
            return Err("answer is too long".to_string());
        }
        normalized.insert(prompt.clone(), Value::String(text));
    }
    Ok(Value::Object(normalized))
}

/// Builds the exact PreToolUse hook response for remote AskUserQuestion answers
/// or ExitPlanMode approval/rejection. Returns `None` for non-PreToolUse kinds.
pub(crate) fn pre_tool_use_hook_payload(
    interaction: &Interaction,
    decision: &InteractionDecision,
) -> Option<Value> {
    match interaction.kind.as_str() {
        "question" => {
            if decision.status != InteractionStatus::Approved {
                return None;
            }
            let answers = decision.answers.as_ref()?;
            let mut updated = interaction.tool_input.as_object()?.clone();
            updated.insert("answers".to_string(), answers.clone());
            Some(json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow",
                    "updatedInput": Value::Object(updated),
                }
            }))
        }
        "plan" => match decision.status {
            InteractionStatus::Approved => {
                if !interaction.tool_input.is_object() {
                    return None;
                }
                Some(json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "allow",
                        "updatedInput": interaction.tool_input,
                    }
                }))
            }
            InteractionStatus::Rejected => {
                let message = decision
                    .message
                    .as_deref()
                    .map(str::trim)
                    .filter(|message| !message.is_empty())
                    .unwrap_or(DEFAULT_DENY_MESSAGE);
                Some(json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "deny",
                        "permissionDecisionReason": message,
                    }
                }))
            }
            _ => None,
        },
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct RespondBody {
    pub action: String,
    pub session_id: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub answers: Option<Value>,
}

pub(crate) async fn respond_interaction(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
    Path(id): Path<String>,
    Json(body): Json<RespondBody>,
) -> Response {
    let action = body.action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "approve" | "reject" | "revise" | "answer") {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_action",
            "action must be approve, reject, revise, or answer",
        );
    }
    let message = match normalize_reject_message(body.message) {
        Ok(message) => message,
        Err(reason) => return error_response(StatusCode::BAD_REQUEST, "invalid_message", reason),
    };
    if body.session_id.trim().is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "missing_session_id",
            "session_id is required",
        );
    }

    // Expire overdue interactions first so a late approval cannot succeed.
    if expire_interaction(&state, &id).await.is_some() {
        return error_response(
            StatusCode::GONE,
            "interaction_expired",
            "interaction has expired",
        );
    }

    let now = now_ms();
    let updated = {
        let mut map = state.interactions.write().await;
        let Some(interaction) = map.get_mut(&id) else {
            return error_response(
                StatusCode::NOT_FOUND,
                "interaction_not_found",
                "interaction not found",
            );
        };
        if interaction.session_id != body.session_id {
            return error_response(
                StatusCode::FORBIDDEN,
                "session_mismatch",
                "interaction does not belong to that session",
            );
        }
        if interaction.status == InteractionStatus::Expired {
            return error_response(
                StatusCode::GONE,
                "interaction_expired",
                "interaction has expired",
            );
        }
        if interaction.status != InteractionStatus::Pending {
            return error_response(
                StatusCode::CONFLICT,
                "interaction_not_pending",
                &format!(
                    "interaction is already {}",
                    serde_json::to_string(&interaction.status).unwrap_or_default()
                ),
            );
        }
        let (desired_status, decision_answers) = match interaction.kind.as_str() {
            "permission" | "plan" => {
                let status = match action.as_str() {
                    "approve" => InteractionStatus::Approved,
                    "reject" => InteractionStatus::Rejected,
                    "revise" if interaction.kind == "plan" => InteractionStatus::Rejected,
                    _ => {
                        return error_response(
                            StatusCode::BAD_REQUEST,
                            "invalid_action",
                            if interaction.kind == "plan" {
                                "action must be approve, reject, or revise for this interaction"
                            } else {
                                "action must be approve or reject for this interaction"
                            },
                        )
                    }
                };
                if action == "revise" && message.is_none() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        "missing_message",
                        "revise requires feedback",
                    );
                }
                if status == InteractionStatus::Approved && message.is_some() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_message",
                        "message is only allowed when rejecting",
                    );
                }
                if body.answers.is_some() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_answers",
                        "answers are only allowed for question interactions",
                    );
                }
                (status, None)
            }
            "question" => {
                if action != "answer" {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_action",
                        "question interactions require action answer",
                    );
                }
                if message.is_some() {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_message",
                        "message is not allowed when answering a question",
                    );
                }
                let Some(answers) = body.answers.as_ref() else {
                    return error_response(
                        StatusCode::BAD_REQUEST,
                        "missing_answers",
                        "answers are required for question interactions",
                    );
                };
                match validate_question_answers(&interaction.tool_input, answers) {
                    Ok(answers) => (InteractionStatus::Approved, Some(answers)),
                    Err(reason) => {
                        return error_response(StatusCode::BAD_REQUEST, "invalid_answers", &reason)
                    }
                }
            }
            _ => {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_interaction_kind",
                    "unsupported interaction kind",
                )
            }
        };
        let previous = interaction.clone();
        if interaction.expires_at <= now {
            interaction.status = InteractionStatus::Expired;
            interaction.resolved_at = Some(now);
        } else {
            interaction.status = desired_status;
            interaction.resolved_at = Some(now);
            interaction.resolved_by = Some(device.id.clone());
            interaction.resolved_by_name = Some(device.name.clone());
            interaction.decision_message = message.clone();
        }
        (interaction.clone(), previous, decision_answers)
    };
    let (updated, previous, decision_answers) = updated;

    if updated.status == InteractionStatus::Expired {
        if let Err(error) = state.save_interaction(&updated).await {
            tracing::error!(error = %error, interaction_id = %updated.id, "failed to persist expired interaction");
            let mut map = state.interactions.write().await;
            map.insert(id.clone(), previous);
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "persistence_failed",
                "failed to persist interaction expiry",
            );
        }
        notify_waiter(
            &state,
            &id,
            InteractionDecision {
                status: InteractionStatus::Expired,
                message: None,
                answers: None,
            },
        )
        .await;
        clear_session_pending(&state, &updated.session_id, &id).await;
        cancel_permission_reminder(&state, &id).await;
        notify_interaction_expired(&state, &updated).await;
        state
            .audit(
                "interaction.expired",
                Some(&device),
                Some(&updated.session_id),
                Some(&updated.id),
                None,
                Some(json!({ "tool": updated.tool_name, "kind": updated.kind })),
            )
            .await;
        let expired_label = match updated.kind.as_str() {
            "question" => "Question request expired",
            "plan" => "Plan approval expired",
            _ => "Permission request expired",
        };
        let _ = state
            .emit(
                &updated.session_id,
                "InteractionExpired",
                format!("{expired_label}: {}", preview(&updated.summary, 120)),
                Some(json!({
                    "interaction_id": updated.id,
                    "kind": updated.kind,
                    "tool": updated.tool_name,
                    "session_id": updated.session_id,
                })),
            )
            .await;
        return error_response(
            StatusCode::GONE,
            "interaction_expired",
            "interaction has expired",
        );
    }

    let outcome = match (updated.kind.as_str(), updated.status) {
        ("question", InteractionStatus::Approved) => "answered",
        (_, InteractionStatus::Approved) => "approved",
        ("plan", InteractionStatus::Rejected) if action == "revise" => "revised",
        _ => "rejected",
    };
    if let Err(error) = state.save_interaction(&updated).await {
        tracing::error!(error = %error, interaction_id = %updated.id, "failed to persist resolved interaction");
        let mut map = state.interactions.write().await;
        map.insert(id.clone(), previous);
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "persistence_failed",
            "failed to persist interaction decision",
        );
    }
    notify_waiter(
        &state,
        &id,
        InteractionDecision {
            status: updated.status,
            message: updated.decision_message.clone(),
            answers: decision_answers,
        },
    )
    .await;
    clear_session_pending(&state, &updated.session_id, &id).await;
    cancel_permission_reminder(&state, &id).await;
    state
        .audit(
            "interaction.resolved",
            Some(&device),
            Some(&updated.session_id),
            Some(&updated.id),
            None,
            Some(json!({
                "outcome": outcome,
                "tool": updated.tool_name,
                "kind": updated.kind,
                "local": device.local,
            })),
        )
        .await;

    let resolved_summary = match updated.kind.as_str() {
        "question" => format!("Question answered: {}", preview(&updated.summary, 120)),
        "plan" => format!("Plan {outcome}: {}", preview(&updated.summary, 120)),
        _ => format!("Permission {outcome}: {}", preview(&updated.summary, 120)),
    };
    let _ = state
        .emit(
            &updated.session_id,
            "InteractionResolved",
            resolved_summary,
            Some(json!({
                "interaction_id": updated.id,
                "kind": updated.kind,
                "tool": updated.tool_name,
                "outcome": outcome,
                "message": updated.decision_message,
                "device_id": device.id,
                "device_name": device.name,
                "by_local": device.local,
            })),
        )
        .await;

    Json(json!({ "interaction": updated })).into_response()
}

pub(crate) async fn pending_interactions(state: &Arc<AppState>) -> Vec<Interaction> {
    expire_interactions(state).await;
    let map = state.interactions.read().await;
    let mut pending: Vec<Interaction> = map
        .values()
        .filter(|i| i.status == InteractionStatus::Pending)
        .cloned()
        .collect();
    drop(map);
    pending.sort_by_key(|i| std::cmp::Reverse(i.created_at));
    pending
}

/// Expires pending interactions for a session when a new prompt starts or the
/// session stops/ends. Resolving the waiter as expired makes the hook return
/// 204 and fall back locally; the interaction can no longer be approved.
pub(crate) async fn cancel_session_pending_interactions(
    state: &Arc<AppState>,
    session_id: &str,
    reason: &str,
) -> Vec<Interaction> {
    let ids: Vec<String> = {
        let map = state.interactions.read().await;
        map.values()
            .filter(|i| i.session_id == session_id && i.status == InteractionStatus::Pending)
            .map(|i| i.id.clone())
            .collect()
    };
    let mut cancelled = Vec::new();
    for id in ids {
        let now = now_ms();
        let updated = {
            let mut map = state.interactions.write().await;
            let Some(interaction) = map.get_mut(&id) else {
                continue;
            };
            if interaction.status != InteractionStatus::Pending {
                continue;
            }
            interaction.status = InteractionStatus::Expired;
            interaction.resolved_at = Some(now);
            interaction.clone()
        };
        if let Err(error) = state.save_interaction(&updated).await {
            tracing::error!(error = %error, interaction_id = %updated.id, "failed to persist cancelled interaction");
        }
        notify_waiter(
            state,
            &id,
            InteractionDecision {
                status: InteractionStatus::Expired,
                message: None,
                answers: None,
            },
        )
        .await;
        clear_session_pending(state, &updated.session_id, &id).await;
        cancel_permission_reminder(state, &id).await;
        state
            .audit(
                "interaction.cancelled",
                None,
                Some(&updated.session_id),
                Some(&updated.id),
                None,
                Some(json!({ "tool": updated.tool_name, "kind": updated.kind, "reason": reason })),
            )
            .await;
        let _ = state
            .emit(
                &updated.session_id,
                "InteractionExpired",
                format!(
                    "Interaction cancelled ({reason}): {}",
                    preview(&updated.summary, 120)
                ),
                Some(json!({
                    "interaction_id": updated.id,
                    "kind": updated.kind,
                    "tool": updated.tool_name,
                    "session_id": updated.session_id,
                    "reason": reason,
                })),
            )
            .await;
        cancelled.push(updated);
    }
    cancelled
}
