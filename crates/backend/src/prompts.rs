//! Remote prompt submission with idempotency, delivery states, and hook confirmation.

use crate::model::*;
use crate::state::{now_ms, preview, AppState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

pub const MAX_PROMPT_CHARS: usize = 100_000;
const MAX_CLIENT_REQUEST_ID_CHARS: usize = 128;
const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct PromptSubmissionRequest {
    pub session_id: String,
    pub project: String,
    pub session_title: String,
    pub transcript_path: String,
    pub cwd: String,
    pub prompt: String,
}

#[derive(Debug, Clone)]
pub enum PromptSubmitOutcome {
    Submitted { detail: Option<String> },
    Uncertain { detail: String },
}

#[derive(Debug, Clone)]
pub struct CreateSessionRequest {
    pub project: String,
    pub prompt: String,
}

#[derive(Debug, Clone)]
pub struct ArchiveSessionRequest {
    pub session_id: String,
    pub project: String,
    pub session_title: String,
    pub transcript_path: String,
    pub cwd: String,
}

/// Abstraction over the mechanism that actually delivers text into Claude Desktop.
pub trait PromptSubmitter: Send + Sync {
    fn submit<'a>(
        &'a self,
        request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>>;

    fn list_projects<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, String>> + Send + 'a>> {
        Box::pin(async {
            Err("prompt automation adapter is not configured (set CRC_UIA_COMMAND)".to_string())
        })
    }

    fn create_session<'a>(
        &'a self,
        _request: CreateSessionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async {
            Err("prompt automation adapter is not configured (set CRC_UIA_COMMAND)".to_string())
        })
    }

    fn archive_session<'a>(
        &'a self,
        _request: ArchiveSessionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async {
            Err("prompt automation adapter is not configured (set CRC_UIA_COMMAND)".to_string())
        })
    }
}

/// Default submitter when no UI automation adapter is configured.
pub struct UnavailablePromptSubmitter;

impl PromptSubmitter for UnavailablePromptSubmitter {
    fn submit<'a>(
        &'a self,
        _request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async {
            Err("prompt automation adapter is not configured (set CRC_UIA_COMMAND)".to_string())
        })
    }
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn truncate_error(message: &str) -> String {
    message.chars().take(MAX_ERROR_CHARS).collect()
}

fn normalize_prompt_newlines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

/// Matches a stored prompt against the `UserPromptSubmit` hook text. Desktop
/// composers may normalize newline/blank-line whitespace while keeping all
/// non-whitespace content intact, so accept exact matches and token-equivalent
/// matches.
pub(crate) fn prompt_text_matches(stored: &str, delivered: &str) -> bool {
    let stored = normalize_prompt_newlines(stored);
    let delivered = normalize_prompt_newlines(delivered);
    stored.trim() == delivered.trim() || stored.split_whitespace().eq(delivered.split_whitespace())
}

#[derive(Debug, Deserialize)]
pub(crate) struct SubmitPromptBody {
    pub prompt: String,
    #[serde(default)]
    pub client_request_id: Option<String>,
    #[serde(default)]
    pub attachment_ids: Vec<String>,
}

pub(crate) async fn submit_prompt(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    Json(body): Json<SubmitPromptBody>,
) -> Response {
    let prompt_chars = body.prompt.chars().count();
    if body.prompt.trim().is_empty() && body.attachment_ids.is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_prompt",
            "prompt must not be empty",
        );
    }
    if prompt_chars > MAX_PROMPT_CHARS {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_prompt",
            "prompt exceeds the maximum supported length",
        );
    }
    let client_request_id = match body.client_request_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if trimmed.chars().count() > MAX_CLIENT_REQUEST_ID_CHARS
                || trimmed.chars().any(char::is_control)
            {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_client_request_id",
                    "client_request_id must be at most 128 printable characters",
                );
            } else {
                Some(trimmed.to_string())
            }
        }
        None => None,
    };

    let session_snapshot = {
        let inner = state.inner.read().await;
        inner
            .sessions
            .get(&session_id)
            .map(|s| (s.state, s.project.clone(), s.title.clone()))
    };
    let Some((session_state, _project, _title)) = session_snapshot else {
        return error_response(
            StatusCode::NOT_FOUND,
            "session_not_found",
            "session not found",
        );
    };
    if matches!(
        session_state,
        SessionState::Closed | SessionState::Disconnected
    ) {
        return error_response(
            StatusCode::CONFLICT,
            "session_closed",
            "session is closed and cannot accept prompts",
        );
    }

    let now = now_ms();
    let attachments = if body.attachment_ids.is_empty() {
        Vec::new()
    } else {
        match crate::attachments::load_attachments_for_prompt(
            &state,
            &session_id,
            &body.attachment_ids,
        )
        .await
        {
            Ok(items) => items,
            Err(error) => return error.response(),
        }
    };
    let base_prompt = if body.prompt.trim().is_empty() {
        "Please inspect the attached file(s).".to_string()
    } else {
        body.prompt.clone()
    };
    let final_prompt = if attachments.is_empty() {
        base_prompt
    } else {
        format!(
            "{}{}",
            base_prompt,
            crate::attachments::prompt_manifest(&attachments)
        )
    };
    if final_prompt.chars().count() > MAX_PROMPT_CHARS {
        return error_response(
            StatusCode::BAD_REQUEST,
            "prompt_too_large",
            "prompt plus attachment manifest exceeds the maximum supported length",
        );
    }
    let attachment_info: Vec<AttachmentInfo> = attachments
        .iter()
        .map(|(info, _path)| info.clone())
        .collect();
    let record = {
        let mut prompts = state.prompts.write().await;
        if let Some(request_id) = client_request_id.as_deref() {
            if let Some(existing) = prompts.values().find(|p| {
                p.session_id == session_id && p.client_request_id.as_deref() == Some(request_id)
            }) {
                return (
                    StatusCode::OK,
                    Json(json!({ "prompt": existing, "deduplicated": true })),
                )
                    .into_response();
            }
        }
        let record = PromptRecord {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.clone(),
            client_request_id: client_request_id.clone(),
            prompt: final_prompt,
            status: PromptStatus::Queued,
            created_at: now,
            updated_at: now,
            submitted_at: None,
            confirmed_at: None,
            claude_prompt_id: None,
            error: None,
            detail: None,
            attachments: attachment_info,
        };
        prompts.insert(record.id.clone(), record.clone());
        record
    };
    if let Err(error) = state.save_prompt(&record).await {
        tracing::error!(error = %error, prompt_id = %record.id, "failed to persist queued prompt");
        state.prompts.write().await.remove(&record.id);
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "persistence_failed",
            "failed to persist prompt",
        );
    }
    state
        .audit(
            "prompt.queued",
            None,
            Some(&session_id),
            None,
            Some(&record.id),
            Some(json!({ "client_request_id": client_request_id })),
        )
        .await;

    let _ = state
        .emit(
            &session_id,
            "PromptQueued",
            format!("Queued prompt: {}", preview(&record.prompt, 120)),
            Some(json!({
                "prompt_id": record.id,
                "client_request_id": client_request_id,
                "status": "QUEUED",
                "attachment_count": record.attachments.len(),
            })),
        )
        .await;

    let prompt_id = record.id.clone();
    let spawn_state = state.clone();
    tokio::spawn(async move {
        run_prompt_submission(spawn_state, prompt_id).await;
    });

    (
        StatusCode::ACCEPTED,
        Json(json!({ "prompt": record, "deduplicated": false })),
    )
        .into_response()
}

async fn emit_prompt_event(
    state: &Arc<AppState>,
    record: &PromptRecord,
    kind: &str,
    summary: String,
) {
    let _ = state
        .emit(
            &record.session_id,
            kind,
            summary,
            Some(json!({
                "prompt_id": record.id,
                "client_request_id": record.client_request_id,
                "status": record.status,
                "detail": record.detail,
                "error": record.error,
            })),
        )
        .await;
}

async fn run_prompt_submission(state: Arc<AppState>, prompt_id: String) {
    // QUEUED -> SENDING
    let sending = {
        let mut prompts = state.prompts.write().await;
        let Some(record) = prompts.get_mut(&prompt_id) else {
            return;
        };
        if record.status != PromptStatus::Queued {
            return;
        }
        record.status = PromptStatus::Sending;
        record.updated_at = now_ms();
        record.clone()
    };
    if let Err(error) = state.save_prompt(&sending).await {
        tracing::error!(error = %error, prompt_id = %sending.id, "failed to persist sending prompt");
    }
    emit_prompt_event(
        &state,
        &sending,
        "PromptSending",
        format!("Sending prompt: {}", preview(&sending.prompt, 120)),
    )
    .await;

    let target = {
        let inner = state.inner.read().await;
        inner.sessions.get(&sending.session_id).map(|s| {
            (
                s.state,
                s.project.clone(),
                s.title.clone(),
                s.transcript_path.clone(),
                s.cwd.clone(),
            )
        })
    };
    let Some((session_state, project, session_title, transcript_path, cwd)) = target else {
        fail_prompt(&state, &prompt_id, "session no longer exists").await;
        return;
    };
    if matches!(
        session_state,
        SessionState::Closed | SessionState::Disconnected
    ) {
        fail_prompt(
            &state,
            &prompt_id,
            "session is closed and cannot accept prompts",
        )
        .await;
        return;
    }

    let request = PromptSubmissionRequest {
        session_id: sending.session_id.clone(),
        project,
        session_title,
        transcript_path,
        cwd,
        prompt: sending.prompt.clone(),
    };
    let outcome = state.submitter.submit(request).await;
    match outcome {
        Ok(PromptSubmitOutcome::Submitted { detail }) => {
            let now = now_ms();
            let transitioned = {
                let mut prompts = state.prompts.write().await;
                let Some(record) = prompts.get_mut(&prompt_id) else {
                    return;
                };
                match record.status {
                    PromptStatus::Sending => {
                        record.status = PromptStatus::Submitted;
                        record.submitted_at = Some(now);
                        record.updated_at = now;
                        record.detail = detail;
                        Some(record.clone())
                    }
                    PromptStatus::Confirmed => {
                        if record.submitted_at.is_none() {
                            record.submitted_at = Some(now);
                        }
                        if record.detail.is_none() {
                            record.detail = detail;
                        }
                        record.updated_at = now;
                        Some(record.clone())
                    }
                    _ => None,
                }
            };
            if let Some(record) = transitioned {
                if let Err(error) = state.save_prompt(&record).await {
                    tracing::error!(error = %error, prompt_id = %record.id, "failed to persist submitted prompt");
                }
                if record.status == PromptStatus::Confirmed {
                    // Confirmation raced with the submitter response; the updated
                    // timestamp/detail was persisted without a duplicate event.
                    return;
                }
                state
                    .audit(
                        "prompt.submitted",
                        None,
                        Some(&record.session_id),
                        None,
                        Some(&record.id),
                        None,
                    )
                    .await;
                emit_prompt_event(
                    &state,
                    &record,
                    "PromptSubmitted",
                    format!("Prompt submitted: {}", preview(&record.prompt, 120)),
                )
                .await;
                spawn_confirmation_timeout(state, prompt_id);
            }
        }
        Ok(PromptSubmitOutcome::Uncertain { detail }) => {
            mark_uncertain(&state, &prompt_id, Some(detail), "delivery uncertain").await;
        }
        Err(error) => {
            fail_prompt(&state, &prompt_id, &error).await;
        }
    }
}

async fn fail_prompt(state: &Arc<AppState>, prompt_id: &str, error: &str) {
    let record = {
        let mut prompts = state.prompts.write().await;
        let Some(record) = prompts.get_mut(prompt_id) else {
            return;
        };
        if record.status != PromptStatus::Sending {
            return;
        }
        record.status = PromptStatus::Failed;
        record.updated_at = now_ms();
        record.error = Some(truncate_error(error));
        record.clone()
    };
    if let Err(persist_error) = state.save_prompt(&record).await {
        tracing::error!(error = %persist_error, prompt_id = %record.id, "failed to persist failed prompt");
    }
    state
        .audit(
            "prompt.failed",
            None,
            Some(&record.session_id),
            None,
            Some(&record.id),
            record.error.as_ref().map(|e| json!({ "error": e })),
        )
        .await;
    emit_prompt_event(
        state,
        &record,
        "PromptFailed",
        format!("Prompt failed: {}", preview(&record.prompt, 100)),
    )
    .await;
}

async fn mark_uncertain(
    state: &Arc<AppState>,
    prompt_id: &str,
    detail: Option<String>,
    summary: &str,
) {
    let record = {
        let mut prompts = state.prompts.write().await;
        let Some(record) = prompts.get_mut(prompt_id) else {
            return;
        };
        if record.status != PromptStatus::Sending {
            return;
        }
        record.status = PromptStatus::DeliveryUncertain;
        record.updated_at = now_ms();
        record.detail = detail;
        record.clone()
    };
    if let Err(persist_error) = state.save_prompt(&record).await {
        tracing::error!(error = %persist_error, prompt_id = %record.id, "failed to persist uncertain prompt");
    }
    state
        .audit(
            "prompt.delivery_uncertain",
            None,
            Some(&record.session_id),
            None,
            Some(&record.id),
            record.detail.as_ref().map(|d| json!({ "detail": d })),
        )
        .await;
    emit_prompt_event(
        state,
        &record,
        "PromptDeliveryUncertain",
        format!("{summary}: {}", preview(&record.prompt, 100)),
    )
    .await;
}

fn spawn_confirmation_timeout(state: Arc<AppState>, prompt_id: String) {
    let wait = Duration::from_millis(state.config.prompt_confirm_timeout_ms);
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        let record = {
            let mut prompts = state.prompts.write().await;
            let Some(record) = prompts.get_mut(&prompt_id) else {
                return;
            };
            if record.status != PromptStatus::Submitted {
                return;
            }
            record.status = PromptStatus::DeliveryUncertain;
            record.updated_at = now_ms();
            record.detail = Some("no confirmation from Claude Code before timeout".to_string());
            record.clone()
        };
        if let Err(error) = state.save_prompt(&record).await {
            tracing::error!(error = %error, prompt_id = %record.id, "failed to persist timed-out prompt");
        }
        state
            .audit(
                "prompt.delivery_uncertain",
                None,
                Some(&record.session_id),
                None,
                Some(&record.id),
                Some(json!({ "reason": "confirmation_timeout" })),
            )
            .await;
        emit_prompt_event(
            &state,
            &record,
            "PromptDeliveryUncertain",
            format!("Delivery unconfirmed: {}", preview(&record.prompt, 100)),
        )
        .await;
    });
}

/// Called after a `UserPromptSubmit` hook event. Confirms the newest in-flight
/// remote prompt for this session whose text exactly matches the hook payload.
pub(crate) async fn confirm_prompt_from_hook(
    state: &Arc<AppState>,
    session_id: &str,
    prompt_text: &str,
    claude_prompt_id: Option<&str>,
) -> bool {
    let now = now_ms();
    let matched = {
        let mut prompts = state.prompts.write().await;
        let mut candidates: Vec<&mut PromptRecord> = prompts
            .values_mut()
            .filter(|p| {
                p.session_id == session_id
                    && prompt_text_matches(&p.prompt, prompt_text)
                    && matches!(p.status, PromptStatus::Sending | PromptStatus::Submitted)
            })
            .collect();
        candidates.sort_by_key(|p| p.created_at);
        if let Some(record) = candidates.last_mut() {
            record.status = PromptStatus::Confirmed;
            record.confirmed_at = Some(now);
            record.updated_at = now;
            record.claude_prompt_id = claude_prompt_id.map(str::to_string);
            Some(record.clone())
        } else {
            None
        }
    };
    if let Some(record) = matched {
        if let Err(error) = state.save_prompt(&record).await {
            tracing::error!(error = %error, prompt_id = %record.id, "failed to persist confirmed prompt");
        }
        let _ = state
            .emit(
                session_id,
                "PromptConfirmed",
                format!("Prompt confirmed: {}", preview(&record.prompt, 120)),
                Some(json!({
                    "prompt_id": record.id,
                    "client_request_id": record.client_request_id,
                    "claude_prompt_id": claude_prompt_id,
                    "status": "CONFIRMED",
                })),
            )
            .await;
        true
    } else {
        false
    }
}

pub(crate) async fn list_session_prompts(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
) -> Response {
    {
        let inner = state.inner.read().await;
        if !inner.sessions.contains_key(&session_id) {
            return error_response(
                StatusCode::NOT_FOUND,
                "session_not_found",
                "session not found",
            );
        }
    }
    let prompts = state.prompts.read().await;
    let mut list: Vec<PromptRecord> = prompts
        .values()
        .filter(|p| p.session_id == session_id)
        .cloned()
        .collect();
    drop(prompts);
    list.sort_by_key(|p| std::cmp::Reverse(p.created_at));
    list.truncate(100);
    Json(json!({ "prompts": list })).into_response()
}

pub(crate) async fn get_prompt(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let prompts = state.prompts.read().await;
    match prompts.get(&id) {
        Some(prompt) => Json(json!({ "prompt": prompt })).into_response(),
        None => error_response(
            StatusCode::NOT_FOUND,
            "prompt_not_found",
            "prompt not found",
        ),
    }
}

#[cfg(test)]
mod unit_tests {
    use super::prompt_text_matches;

    #[test]
    fn prompt_text_matches_normalizes_desktop_whitespace() {
        let stored = "Please inspect the attached file(s).\n\nAttached files (local workstation paths):\n- photo.png (image/png, 12 bytes): C:\\work\\uploads\\id\n";
        assert!(prompt_text_matches(stored, stored));
        assert!(prompt_text_matches(stored, &stored.replace('\n', "\r\n")));
        assert!(prompt_text_matches(stored, &stored.replace('\n', " ")));
        assert!(prompt_text_matches(
            stored,
            &format!(
                "  {}  ",
                stored.split_whitespace().collect::<Vec<_>>().join(" ")
            )
        ));
        assert!(!prompt_text_matches(stored, ""));
        assert!(!prompt_text_matches(
            stored,
            &stored.replace("photo.png", "other.png")
        ));
        assert!(!prompt_text_matches(stored, &stored[..stored.len() - 5]));
    }
}
