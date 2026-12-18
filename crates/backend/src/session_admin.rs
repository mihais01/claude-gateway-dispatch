//! Remote session creation, project listing, and archiving through UI automation.

use crate::auth::AuthDevice;
use crate::prompts::{
    prompt_text_matches, ArchiveSessionRequest, CreateSessionRequest, PromptSubmitOutcome,
    MAX_PROMPT_CHARS,
};
use crate::state::*;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_PROJECT_CHARS: usize = 200;
const MAX_CLIENT_REQUEST_ID_CHARS: usize = 128;
const MAX_CREATION_RECORDS: usize = 200;
const MAX_ERROR_CHARS: usize = 500;

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn truncate_error(message: &str) -> String {
    message.chars().take(MAX_ERROR_CHARS).collect()
}

fn validate_client_request_id(raw: Option<String>) -> Result<Option<String>, Response> {
    match raw {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.chars().count() > MAX_CLIENT_REQUEST_ID_CHARS
                || trimmed.chars().any(char::is_control)
            {
                Err(error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_client_request_id",
                    "client_request_id must be at most 128 printable characters",
                ))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        None => Ok(None),
    }
}

pub(crate) async fn list_projects(State(state): State<Arc<AppState>>) -> Response {
    match state.submitter.list_projects().await {
        Ok(projects) => Json(json!({ "projects": projects })).into_response(),
        Err(error) => error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "automation_unavailable",
            &truncate_error(&error),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateSessionBody {
    pub project: String,
    pub prompt: String,
    #[serde(default)]
    pub client_request_id: Option<String>,
}

async fn creation_response(state: &Arc<AppState>, record: SessionCreationRecord) -> Response {
    match &record.outcome {
        SessionCreationOutcome::Created(session_id) => {
            let session = {
                let inner = state.inner.read().await;
                inner
                    .sessions
                    .get(session_id)
                    .filter(|session| !session.archived)
                    .cloned()
            };
            let mut body = json!({
                "status": "created",
                "creation_id": record.id,
                "session_id": session_id,
                "detail": record.detail,
            });
            if let Some(session) = session {
                body["session"] = serde_json::to_value(session).unwrap_or(serde_json::Value::Null);
            }
            (StatusCode::CREATED, Json(body)).into_response()
        }
        SessionCreationOutcome::Pending => (
            StatusCode::ACCEPTED,
            Json(json!({
                "status": "pending",
                "creation_id": record.id,
                "detail": record.detail,
            })),
        )
            .into_response(),
    }
}

pub(crate) async fn create_session(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
    Json(body): Json<CreateSessionBody>,
) -> Response {
    let project = body.project.trim().to_string();
    if project.is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_project",
            "project must not be empty",
        );
    }
    if project.chars().count() > MAX_PROJECT_CHARS || project.chars().any(|c| c.is_control()) {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_project",
            "project is invalid or too long",
        );
    }
    if body.prompt.trim().is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_prompt",
            "prompt must not be empty",
        );
    }
    if body.prompt.chars().count() > MAX_PROMPT_CHARS {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_prompt",
            "prompt exceeds the maximum supported length",
        );
    }
    let client_request_id = match validate_client_request_id(body.client_request_id) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let prompt = body.prompt.trim().to_string();

    let _guard = state.session_create_lock.lock().await;

    if let Some(request_id) = client_request_id.as_deref() {
        let existing = {
            let map = state.session_creations.lock().await;
            map.values()
                .find(|record| record.client_request_id.as_deref() == Some(request_id))
                .cloned()
        };
        if let Some(record) = existing {
            return creation_response(&state, record).await;
        }
    }

    let creation_id = Uuid::new_v4().to_string();
    {
        let mut map = state.session_creations.lock().await;
        if map.len() >= MAX_CREATION_RECORDS {
            if let Some(oldest) = map
                .values()
                .min_by_key(|record| record.created_at)
                .map(|record| record.id.clone())
            {
                map.remove(&oldest);
            }
        }
        map.insert(
            creation_id.clone(),
            SessionCreationRecord {
                id: creation_id.clone(),
                client_request_id: client_request_id.clone(),
                outcome: SessionCreationOutcome::Pending,
                detail: None,
                created_at: now_ms(),
            },
        );
    }

    let before_ids: HashSet<String> = {
        let inner = state.inner.read().await;
        inner.sessions.keys().cloned().collect()
    };

    let outcome = state
        .submitter
        .create_session(CreateSessionRequest {
            project: project.clone(),
            prompt: prompt.clone(),
        })
        .await;

    match outcome {
        Err(error) => {
            let mut map = state.session_creations.lock().await;
            if map
                .get(&creation_id)
                .is_some_and(|record| record.client_request_id == client_request_id)
            {
                map.remove(&creation_id);
            }
            error_response(
                StatusCode::BAD_GATEWAY,
                "automation_failed",
                &truncate_error(&error),
            )
        }
        Ok(PromptSubmitOutcome::Uncertain { detail }) => {
            let record = {
                let mut map = state.session_creations.lock().await;
                let record = map.get_mut(&creation_id).expect("inserted above");
                record.detail = Some(detail);
                record.clone()
            };
            creation_response(&state, record).await
        }
        Ok(PromptSubmitOutcome::Submitted { detail }) => {
            let deadline = Instant::now()
                + Duration::from_millis(state.config.prompt_confirm_timeout_ms.max(1000));
            let mut matched_session_id = None;
            loop {
                {
                    let inner = state.inner.read().await;
                    if let Some(session) = inner.sessions.values().find(|session| {
                        !before_ids.contains(&session.id)
                            && !session.archived
                            && prompt_text_matches(&prompt, &session.last_prompt)
                    }) {
                        matched_session_id = Some(session.id.clone());
                    }
                }
                if matched_session_id.is_some() || Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let record = {
                let mut map = state.session_creations.lock().await;
                let record = map.get_mut(&creation_id).expect("inserted above");
                if let Some(session_id) = matched_session_id {
                    record.outcome = SessionCreationOutcome::Created(session_id);
                    record.detail = detail;
                } else {
                    record.detail = Some(detail.unwrap_or_else(|| {
                        "initial prompt submitted; awaiting session hooks".to_string()
                    }));
                }
                record.clone()
            };
            state
                .audit(
                    "session.creation_requested",
                    Some(&device),
                    match &record.outcome {
                        SessionCreationOutcome::Created(id) => Some(id.as_str()),
                        SessionCreationOutcome::Pending => None,
                    },
                    None,
                    None,
                    Some(json!({ "creation_id": record.id, "project": project, "status": match record.outcome { SessionCreationOutcome::Created(_) => "created", SessionCreationOutcome::Pending => "pending" } })),
                )
                .await;
            creation_response(&state, record).await
        }
    }
}

pub(crate) async fn archive_session(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
    Path(session_id): Path<String>,
) -> Response {
    let snapshot = {
        let inner = state.inner.read().await;
        inner.sessions.get(&session_id).cloned()
    };
    let Some(session) = snapshot else {
        return error_response(
            StatusCode::NOT_FOUND,
            "session_not_found",
            "session not found",
        );
    };
    if session.archived {
        return Json(json!({ "status": "archived", "session": session })).into_response();
    }
    let outcome = state
        .submitter
        .archive_session(ArchiveSessionRequest {
            session_id: session.id.clone(),
            project: session.project.clone(),
            session_title: session.title.clone(),
            transcript_path: session.transcript_path.clone(),
            cwd: session.cwd.clone(),
        })
        .await;
    match outcome {
        Ok(PromptSubmitOutcome::Submitted { detail }) => {
            let updated = {
                let mut inner = state.inner.write().await;
                match inner.sessions.get_mut(&session_id) {
                    Some(current) if !current.archived => {
                        current.archived = true;
                        current.pending_interaction = None;
                        current.last_activity = now_ms();
                        Some(current.clone())
                    }
                    Some(current) => Some(current.clone()),
                    None => None,
                }
            };
            let Some(updated) = updated else {
                return error_response(
                    StatusCode::NOT_FOUND,
                    "session_not_found",
                    "session not found",
                );
            };
            crate::interactions::cancel_session_pending_interactions(
                &state,
                &session_id,
                "session archived",
            )
            .await;
            if let Err(error) = state.save_session(&updated).await {
                tracing::error!(error = %error, session_id = %session_id, "failed to persist archived session");
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "persistence_failed",
                    "failed to persist archived session",
                );
            }
            state
                .audit(
                    "session.archived",
                    Some(&device),
                    Some(&session_id),
                    None,
                    None,
                    Some(json!({ "detail": detail })),
                )
                .await;
            state
                .emit(
                    &session_id,
                    "SessionArchived",
                    format!("Session archived: {}", preview(&updated.title, 120)),
                    Some(json!({ "session_id": session_id, "archived": true })),
                )
                .await;
            Json(json!({ "status": "archived", "session": updated })).into_response()
        }
        Ok(PromptSubmitOutcome::Uncertain { detail }) => error_response(
            StatusCode::GATEWAY_TIMEOUT,
            "archive_uncertain",
            &truncate_error(&detail),
        ),
        Err(error) => error_response(
            StatusCode::BAD_GATEWAY,
            "archive_failed",
            &truncate_error(&error),
        ),
    }
}
