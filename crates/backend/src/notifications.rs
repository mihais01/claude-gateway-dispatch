//! Notification engine: provider abstraction (self-hosted ntfy), privacy-safe
//! formatting, dedup/outbox persistence, quiet hours, per-session preferences,
//! permission reminders, retries, and notification management APIs.

use crate::auth::AuthDevice;
use crate::model::*;
use crate::state::{now_ms, preview, AppState, Config};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use uuid::Uuid;

const SETTINGS_KEY: &str = "notification_settings";
const MAX_NOTIFICATION_RETURN: i64 = 200;
const MAX_NOTIFICATION_ATTEMPTS_CAP: u32 = 10;
const MAX_REMINDER_MS: u64 = 3_600_000;
const MAX_QUIET_MINUTES: u32 = 24 * 60 - 1;

#[derive(Debug, Clone)]
pub struct NotificationMessage {
    pub title: String,
    pub body: String,
    pub priority: NotificationPriority,
    pub tags: Vec<String>,
    pub click_url: Option<String>,
    pub actions: Vec<Value>,
}

#[derive(Debug, Clone)]
pub struct NotificationReceipt {
    pub provider_id: Option<String>,
}

/// Delivery provider abstraction. `ntfy` is implemented; contributors can add
/// other providers without touching the notification engine.
pub trait NotificationProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn is_configured(&self) -> bool;
    fn send<'a>(
        &'a self,
        message: NotificationMessage,
    ) -> Pin<Box<dyn Future<Output = Result<NotificationReceipt, String>> + Send + 'a>>;
}

pub struct NoopNotificationProvider;

impl NotificationProvider for NoopNotificationProvider {
    fn provider_name(&self) -> &'static str {
        "none"
    }

    fn is_configured(&self) -> bool {
        false
    }

    fn send<'a>(
        &'a self,
        _message: NotificationMessage,
    ) -> Pin<Box<dyn Future<Output = Result<NotificationReceipt, String>> + Send + 'a>> {
        Box::pin(async { Err("notification provider is not configured".to_string()) })
    }
}

#[derive(Clone)]
pub(crate) enum NtfyAuth {
    Bearer(String),
    Basic { username: String, password: String },
}

pub struct NtfyProvider {
    base_url: String,
    topic: String,
    auth: Option<NtfyAuth>,
    client: Client,
}

impl NtfyProvider {
    pub fn new(
        base_url: &str,
        topic: &str,
        token: Option<&str>,
        username: Option<&str>,
        password: Option<&str>,
        timeout: Duration,
    ) -> Result<Self, String> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        let parsed = reqwest::Url::parse(&base).map_err(|e| format!("invalid ntfy_url: {e}"))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err("ntfy_url must use http:// or https://".to_string());
        }
        if parsed.host_str().is_none() {
            return Err("ntfy_url must include a host".to_string());
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("ntfy_url must not contain credentials; use ntfy_token or ntfy_username/ntfy_password".to_string());
        }
        let topic = topic.trim().trim_matches('/');
        if topic.is_empty()
            || topic.len() > 64
            || !topic
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(
                "ntfy_topic must be 1-64 characters of letters, digits, '_' or '-'".to_string(),
            );
        }
        let token = token.map(str::trim).filter(|v| !v.is_empty());
        let username = username.map(str::trim).filter(|v| !v.is_empty());
        let auth = if let Some(token) = token {
            Some(NtfyAuth::Bearer(token.to_string()))
        } else {
            username.map(|username| NtfyAuth::Basic {
                username: username.to_string(),
                password: password.unwrap_or("").to_string(),
            })
        };
        let client = Client::builder()
            .timeout(timeout)
            .user_agent(format!(
                "claude-remote-control/{}",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|e| format!("failed to build ntfy HTTP client: {e}"))?;
        Ok(Self {
            base_url: base,
            topic: topic.to_string(),
            auth,
            client,
        })
    }
}

impl NotificationProvider for NtfyProvider {
    fn provider_name(&self) -> &'static str {
        "ntfy"
    }

    fn is_configured(&self) -> bool {
        true
    }

    fn send<'a>(
        &'a self,
        message: NotificationMessage,
    ) -> Pin<Box<dyn Future<Output = Result<NotificationReceipt, String>> + Send + 'a>> {
        Box::pin(async move {
            let mut body = Map::new();
            // ntfy parses publish JSON only when posted to the server root and
            // the target topic is carried in the body. Posting JSON to
            // `{base}/{topic}` publishes the serialized JSON as plain text.
            body.insert("topic".into(), json!(self.topic));
            body.insert("title".into(), json!(message.title));
            body.insert("message".into(), json!(message.body));
            body.insert("priority".into(), json!(message.priority.as_u8()));
            body.insert("tags".into(), json!(message.tags));
            if let Some(click) = &message.click_url {
                body.insert("click".into(), json!(click));
            }
            if !message.actions.is_empty() {
                body.insert("actions".into(), json!(message.actions));
            }
            let mut request = self
                .client
                .post(&self.base_url)
                .header("accept", "application/json")
                .json(&Value::Object(body));
            request = match &self.auth {
                Some(NtfyAuth::Bearer(token)) => request.bearer_auth(token),
                Some(NtfyAuth::Basic { username, password }) => {
                    request.basic_auth(username, Some(password))
                }
                None => request,
            };
            let response = request.send().await.map_err(|error| {
                // Strip URL/topic from transport errors so private topic names
                // are not persisted in outbox errors or logs.
                format!("ntfy request failed: {}", error.without_url())
            })?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "ntfy returned HTTP {}: {}",
                    status.as_u16(),
                    preview(&text, 200)
                ));
            }
            let provider_id = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| value.get("id").and_then(Value::as_str).map(str::to_string));
            Ok(NotificationReceipt { provider_id })
        })
    }
}

pub fn build_notification_provider(
    config: &Config,
) -> Result<Arc<dyn NotificationProvider>, String> {
    let url = config
        .ntfy_url
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let topic = config
        .ntfy_topic
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    match (url, topic) {
        (Some(url), Some(topic)) => Ok(Arc::new(NtfyProvider::new(
            url,
            topic,
            config.ntfy_token.as_deref(),
            config.ntfy_username.as_deref(),
            config.ntfy_password.as_deref(),
            Duration::from_secs(5),
        )?)),
        (None, None) => Ok(Arc::new(NoopNotificationProvider)),
        _ => Err("ntfy_url and ntfy_topic must be configured together".to_string()),
    }
}

struct NotificationCandidate {
    dedupe_key: String,
    session_id: Option<String>,
    interaction_id: Option<String>,
    kind: String,
    title: String,
    body: String,
    priority: NotificationPriority,
    tags: Vec<String>,
    click_url: Option<String>,
}

fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub fn deep_link_for(session_id: &str, interaction_id: Option<&str>) -> String {
    let mut link = format!(
        "claude-remote-control://session/{}",
        encode_component(session_id)
    );
    if let Some(interaction_id) = interaction_id {
        link.push_str("?interaction=");
        link.push_str(&encode_component(interaction_id));
    }
    link
}

fn truncate_error(message: &str) -> String {
    message.chars().take(300).collect()
}

fn local_minutes_now() -> u32 {
    let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    u32::from(now.hour()) * 60 + u32::from(now.minute())
}

fn in_quiet_hours(settings: &NotificationSettings, minutes: u32) -> bool {
    if !settings.quiet_hours_enabled {
        return false;
    }
    let start = settings.quiet_hours_start_minutes.min(MAX_QUIET_MINUTES);
    let end = settings.quiet_hours_end_minutes.min(MAX_QUIET_MINUTES);
    if start == end {
        return false;
    }
    if start < end {
        minutes >= start && minutes < end
    } else {
        minutes >= start || minutes < end
    }
}

fn with_project(sentence: String, project: &str, settings: &NotificationSettings) -> String {
    if settings.include_project_name && !project.is_empty() {
        format!("{sentence} Project: {project}.")
    } else {
        sentence
    }
}

fn operation_preview(interaction: &Interaction) -> String {
    if let Some(command) = interaction
        .tool_input
        .get("command")
        .and_then(Value::as_str)
    {
        preview(command, 140)
    } else if let Some(file) = interaction
        .tool_input
        .get("file_path")
        .and_then(Value::as_str)
    {
        preview(file, 140)
    } else {
        preview(&interaction.tool_input.to_string(), 140)
    }
}

async fn persist_record(state: &Arc<AppState>, record: &NotificationRecord) {
    if let Some(store) = &state.store {
        if let Err(error) = store.update_notification(record).await {
            tracing::error!(error = %error, notification_id = record.id, "failed to update notification");
        }
        return;
    }
    let mut ring = state.notification_records.write().await;
    if let Some(existing) = ring.iter_mut().find(|item| item.id == record.id) {
        *existing = record.clone();
    }
}

async fn get_record(state: &Arc<AppState>, id: i64) -> Option<NotificationRecord> {
    if let Some(store) = &state.store {
        return match store.get_notification(id).await {
            Ok(record) => record,
            Err(error) => {
                tracing::error!(error = %error, notification_id = id, "failed to load notification");
                None
            }
        };
    }
    let ring = state.notification_records.read().await;
    ring.iter().find(|item| item.id == id).cloned()
}

async fn insert_record(
    state: &Arc<AppState>,
    mut record: NotificationRecord,
) -> Option<NotificationRecord> {
    if let Some(store) = &state.store {
        match store.insert_notification(&record).await {
            Ok(Some(id)) => {
                record.id = id;
                return Some(record);
            }
            Ok(None) => return None,
            Err(error) => {
                tracing::error!(error = %error, "failed to insert notification outbox row");
                return None;
            }
        }
    }
    {
        let mut dedupe = state.notification_dedupe.write().await;
        if !dedupe.insert(record.dedupe_key.clone()) {
            return None;
        }
    }
    record.id = state.next_notification_id.fetch_add(1, Ordering::Relaxed);
    {
        let mut ring = state.notification_records.write().await;
        ring.push_back(record.clone());
        while ring.len() > 500 {
            ring.pop_front();
        }
    }
    Some(record)
}

async fn enqueue_notification(
    state: &Arc<AppState>,
    candidate: NotificationCandidate,
) -> Option<NotificationRecord> {
    let settings = state.notification_settings.read().await.clone();
    let now = now_ms();
    let mut status = NotificationDeliveryStatus::Pending;
    let mut reason: Option<String> = None;
    if !state.notifier.is_configured() {
        status = NotificationDeliveryStatus::Suppressed;
        reason = Some("provider_not_configured".to_string());
    } else if !settings.enabled {
        status = NotificationDeliveryStatus::Suppressed;
        reason = Some("disabled".to_string());
    }
    if status == NotificationDeliveryStatus::Pending {
        if let Some(session_id) = candidate.session_id.as_deref() {
            let prefs = state.session_notification_prefs.read().await;
            if prefs.get(session_id).is_some_and(|prefs| prefs.muted) {
                status = NotificationDeliveryStatus::Suppressed;
                reason = Some("session_muted".to_string());
            } else if candidate.kind == "permission_reminder"
                && prefs
                    .get(session_id)
                    .is_some_and(|prefs| !prefs.reminders_enabled)
            {
                status = NotificationDeliveryStatus::Suppressed;
                reason = Some("reminders_disabled".to_string());
            }
        }
    }
    if status == NotificationDeliveryStatus::Pending
        && in_quiet_hours(&settings, local_minutes_now())
        && !(settings.quiet_hours_bypass_urgent && candidate.priority >= NotificationPriority::High)
    {
        status = NotificationDeliveryStatus::Suppressed;
        reason = Some("quiet_hours".to_string());
    }
    let actions = candidate
        .click_url
        .as_ref()
        .map(|click| {
            vec![
                json!({ "action": "view", "label": "Open in Claude Remote Control", "url": click }),
            ]
        })
        .unwrap_or_default();
    let record = NotificationRecord {
        id: 0,
        dedupe_key: candidate.dedupe_key,
        session_id: candidate.session_id,
        interaction_id: candidate.interaction_id,
        kind: candidate.kind,
        title: candidate.title,
        body: candidate.body,
        priority: candidate.priority,
        tags: candidate.tags,
        click_url: candidate.click_url,
        actions,
        status,
        attempts: 0,
        created_at: now,
        updated_at: now,
        sent_at: None,
        error: None,
        reason,
    };
    let stored = insert_record(state, record).await?;
    if stored.status == NotificationDeliveryStatus::Pending {
        let state_clone = state.clone();
        let id = stored.id;
        tokio::spawn(async move {
            deliver_notification(state_clone, id).await;
        });
    }
    Some(stored)
}

pub(crate) async fn deliver_notification(state: Arc<AppState>, id: i64) {
    let Some(mut record) = get_record(&state, id).await else {
        return;
    };
    if record.status != NotificationDeliveryStatus::Pending {
        return;
    }
    let max_attempts = state
        .config
        .notification_max_attempts
        .clamp(1, MAX_NOTIFICATION_ATTEMPTS_CAP);
    let base_ms = state.config.notification_retry_base_ms;
    let message = NotificationMessage {
        title: record.title.clone(),
        body: record.body.clone(),
        priority: record.priority,
        tags: record.tags.clone(),
        click_url: record.click_url.clone(),
        actions: record.actions.clone(),
    };
    while record.attempts < max_attempts {
        record.attempts += 1;
        match state.notifier.send(message.clone()).await {
            Ok(_receipt) => {
                record.status = NotificationDeliveryStatus::Sent;
                record.sent_at = Some(now_ms());
                record.updated_at = now_ms();
                record.error = None;
                persist_record(&state, &record).await;
                return;
            }
            Err(error) => {
                record.error = Some(truncate_error(&error));
                record.updated_at = now_ms();
                if record.attempts >= max_attempts {
                    record.status = NotificationDeliveryStatus::Failed;
                    persist_record(&state, &record).await;
                    state
                        .audit(
                            "notification.failed",
                            None,
                            record.session_id.as_deref(),
                            record.interaction_id.as_deref(),
                            None,
                            Some(json!({ "notification_id": record.id, "kind": record.kind, "attempts": record.attempts })),
                        )
                        .await;
                    return;
                }
                persist_record(&state, &record).await;
                let exponent = record.attempts.saturating_sub(1).min(16);
                let delay =
                    Duration::from_millis(base_ms.saturating_mul(1u64 << exponent).min(10_000));
                tokio::time::sleep(delay).await;
            }
        }
    }
}

pub(crate) async fn resume_pending_notifications(state: &Arc<AppState>) {
    let Some(store) = &state.store else {
        return;
    };
    match store.pending_notifications(1000).await {
        Ok(pending) => {
            if !pending.is_empty() {
                tracing::info!(count = pending.len(), "resuming pending notifications");
            }
            for record in pending {
                let state_clone = state.clone();
                tokio::spawn(async move {
                    deliver_notification(state_clone, record.id).await;
                });
            }
        }
        Err(error) => tracing::error!(error = %error, "failed to load pending notifications"),
    }
}

async fn session_snapshot(state: &Arc<AppState>, session_id: &str) -> Option<Session> {
    let inner = state.inner.read().await;
    inner.sessions.get(session_id).cloned()
}

fn permission_click_url(interaction: &Interaction) -> String {
    deep_link_for(&interaction.session_id, Some(&interaction.id))
}

/// Privacy-safe view of an untrusted hook tool name: only short plain
/// identifiers are shown; anything unusual is replaced by a generic label.
fn safe_tool_label(tool_name: &str) -> String {
    let trimmed = tool_name.trim();
    let valid = !trimmed.is_empty()
        && trimmed.chars().count() <= 64
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
    if valid {
        trimmed.to_string()
    } else {
        "a tool".to_string()
    }
}

pub(crate) async fn notify_permission_requested(
    state: &Arc<AppState>,
    session: Option<&Session>,
    interaction: &Interaction,
) {
    let settings = state.notification_settings.read().await.clone();
    let project = session
        .map(|session| session.project.as_str())
        .unwrap_or(interaction.project.as_str());
    let tool_label = safe_tool_label(&interaction.tool_name);
    let (title, body) = if settings.privacy_safe_content {
        (
            "Permission needed".to_string(),
            with_project(
                format!("Claude needs permission to use {tool_label}."),
                project,
                &settings,
            ),
        )
    } else {
        let detail = operation_preview(interaction);
        (
            "Permission needed".to_string(),
            with_project(
                format!("Claude needs permission to use {tool_label}: {detail}"),
                project,
                &settings,
            ),
        )
    };
    let _ = enqueue_notification(
        state,
        NotificationCandidate {
            dedupe_key: format!("permission_required:{}", interaction.id),
            session_id: Some(interaction.session_id.clone()),
            interaction_id: Some(interaction.id.clone()),
            kind: "permission_required".to_string(),
            title,
            body,
            priority: NotificationPriority::High,
            tags: vec!["warning".to_string(), "lock".to_string()],
            click_url: Some(permission_click_url(interaction)),
        },
    )
    .await;

    let delay_ms = settings.permission_reminder_ms;
    let remaining_ms = interaction.expires_at.saturating_sub(now_ms());
    if delay_ms > 0 && remaining_ms > delay_ms {
        let state_clone = state.clone();
        let interaction_id = interaction.id.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            let still_pending = {
                let interactions = state_clone.interactions.read().await;
                interactions.get(&interaction_id).is_some_and(|item| {
                    item.status == InteractionStatus::Pending && item.expires_at > now_ms()
                })
            };
            state_clone
                .notification_reminders
                .lock()
                .await
                .remove(&interaction_id);
            if still_pending {
                notify_permission_reminder(&state_clone, &interaction_id).await;
            }
        })
        .abort_handle();
        let mut reminders = state.notification_reminders.lock().await;
        if let Some(previous) = reminders.insert(interaction.id.clone(), handle) {
            previous.abort();
        }
    }
}

pub(crate) async fn cancel_permission_reminder(state: &Arc<AppState>, interaction_id: &str) {
    if let Some(handle) = state
        .notification_reminders
        .lock()
        .await
        .remove(interaction_id)
    {
        handle.abort();
    }
}

async fn cancel_session_reminders(state: &Arc<AppState>, session_id: &str) {
    let interaction_ids: Vec<String> = {
        let interactions = state.interactions.read().await;
        interactions
            .values()
            .filter(|interaction| {
                interaction.session_id == session_id
                    && interaction.status == InteractionStatus::Pending
            })
            .map(|interaction| interaction.id.clone())
            .collect()
    };
    let mut reminders = state.notification_reminders.lock().await;
    for interaction_id in interaction_ids {
        if let Some(handle) = reminders.remove(&interaction_id) {
            handle.abort();
        }
    }
}

async fn notify_permission_reminder(state: &Arc<AppState>, interaction_id: &str) {
    let interaction = {
        let interactions = state.interactions.read().await;
        let Some(item) = interactions.get(interaction_id) else {
            return;
        };
        if item.status != InteractionStatus::Pending || item.expires_at <= now_ms() {
            return;
        }
        item.clone()
    };
    let settings = state.notification_settings.read().await.clone();
    let session = session_snapshot(state, &interaction.session_id).await;
    let project = session
        .as_ref()
        .map(|session| session.project.as_str())
        .unwrap_or(interaction.project.as_str());
    let tool_label = safe_tool_label(&interaction.tool_name);
    let body = if settings.privacy_safe_content {
        with_project(
            format!("A permission request for {tool_label} is still waiting for your decision."),
            project,
            &settings,
        )
    } else {
        with_project(
            format!(
                "Permission still waiting for {tool_label}: {}",
                operation_preview(&interaction)
            ),
            project,
            &settings,
        )
    };
    let _ = enqueue_notification(
        state,
        NotificationCandidate {
            dedupe_key: format!("permission_reminder:{}", interaction.id),
            session_id: Some(interaction.session_id.clone()),
            interaction_id: Some(interaction.id.clone()),
            kind: "permission_reminder".to_string(),
            title: "Permission still waiting".to_string(),
            body,
            priority: NotificationPriority::Urgent,
            tags: vec!["bell".to_string(), "warning".to_string()],
            click_url: Some(permission_click_url(&interaction)),
        },
    )
    .await;
}

pub(crate) async fn notify_interaction_expired(state: &Arc<AppState>, interaction: &Interaction) {
    let settings = state.notification_settings.read().await.clone();
    let session = session_snapshot(state, &interaction.session_id).await;
    let project = session
        .as_ref()
        .map(|session| session.project.as_str())
        .unwrap_or(interaction.project.as_str());
    let (title, safe_body, full_body) = match interaction.kind.as_str() {
        "question" => (
            "Question request expired",
            "A question from Claude expired without an answer.".to_string(),
            format!(
                "Question request expired: {}",
                preview(&interaction.summary, 140)
            ),
        ),
        "plan" => (
            "Plan approval expired",
            "A plan approval request expired without a decision.".to_string(),
            format!(
                "Plan approval expired: {}",
                preview(&interaction.summary, 140)
            ),
        ),
        _ => (
            "Permission request expired",
            "A permission request expired without a decision.".to_string(),
            format!(
                "Permission request expired: {}",
                preview(&interaction.summary, 140)
            ),
        ),
    };
    let body = if settings.privacy_safe_content {
        with_project(safe_body, project, &settings)
    } else {
        with_project(full_body, project, &settings)
    };
    let _ = enqueue_notification(
        state,
        NotificationCandidate {
            dedupe_key: format!("interaction_expired:{}", interaction.id),
            session_id: Some(interaction.session_id.clone()),
            interaction_id: Some(interaction.id.clone()),
            kind: "interaction_expired".to_string(),
            title: title.to_string(),
            body,
            priority: NotificationPriority::Default,
            tags: vec!["hourglass".to_string()],
            click_url: Some(permission_click_url(interaction)),
        },
    )
    .await;
}

pub(crate) async fn notify_for_event(state: &Arc<AppState>, event: &Event) {
    let kind = match event.kind.as_str() {
        "AssistantTurnCompleted" => "turn_completed",
        "TaskCompleted" => "task_completed",
        "SessionFailed" => "session_failed",
        "SessionDisconnected" => "session_disconnected",
        _ => return,
    };
    let settings = state.notification_settings.read().await.clone();
    let session = session_snapshot(state, &event.session_id).await;
    let project = session
        .as_ref()
        .map(|session| session.project.as_str())
        .unwrap_or("");
    let background_count = event
        .detail
        .as_ref()
        .and_then(|detail| detail.get("background_tasks"))
        .and_then(Value::as_array)
        .map(|items| items.len())
        .unwrap_or(0);
    let (title, body, priority, tags) = match kind {
        "turn_completed" => {
            let (title, body) = if settings.privacy_safe_content {
                let mut body = with_project(
                    "Claude finished responding.".to_string(),
                    project,
                    &settings,
                );
                if background_count > 0 {
                    body.push_str(" Background work is still running.");
                }
                (
                    if background_count > 0 {
                        "Claude finished responding (background work running)".to_string()
                    } else {
                        "Claude finished responding".to_string()
                    },
                    body,
                )
            } else {
                let mut body = with_project(
                    format!(
                        "Claude finished responding: {}",
                        preview(&event.summary, 160)
                    ),
                    project,
                    &settings,
                );
                if background_count > 0 {
                    body.push_str(" Background work is still running.");
                }
                ("Claude finished responding".to_string(), body)
            };
            (
                title,
                body,
                NotificationPriority::Default,
                vec!["white_check_mark".to_string()],
            )
        }
        "task_completed" => {
            let body = if settings.privacy_safe_content {
                with_project(
                    "A tracked task was completed.".to_string(),
                    project,
                    &settings,
                )
            } else {
                with_project(
                    format!("Task completed: {}", preview(&event.summary, 160)),
                    project,
                    &settings,
                )
            };
            (
                "Task completed".to_string(),
                body,
                NotificationPriority::Default,
                vec!["white_check_mark".to_string()],
            )
        }
        "session_failed" => {
            let body = if settings.privacy_safe_content {
                with_project(
                    "A Claude session stopped with an error.".to_string(),
                    project,
                    &settings,
                )
            } else {
                with_project(
                    format!("Claude session failed: {}", preview(&event.summary, 160)),
                    project,
                    &settings,
                )
            };
            (
                "Claude session failed".to_string(),
                body,
                NotificationPriority::High,
                vec!["rotating_light".to_string()],
            )
        }
        _ => {
            let body = if settings.privacy_safe_content {
                with_project(
                    "A Claude session disconnected.".to_string(),
                    project,
                    &settings,
                )
            } else {
                with_project(
                    format!("Session disconnected: {}", preview(&event.summary, 160)),
                    project,
                    &settings,
                )
            };
            (
                "Session disconnected".to_string(),
                body,
                NotificationPriority::High,
                vec!["electric_plug".to_string()],
            )
        }
    };
    let _ = enqueue_notification(
        state,
        NotificationCandidate {
            dedupe_key: format!("{kind}:{}:{}", event.session_id, event.seq),
            session_id: Some(event.session_id.clone()),
            interaction_id: None,
            kind: kind.to_string(),
            title,
            body,
            priority,
            tags,
            click_url: Some(deep_link_for(&event.session_id, None)),
        },
    )
    .await;
}

// ---------------------------------------------------------------------------
// Settings and APIs
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
pub(crate) struct NotificationSettingsUpdate {
    pub enabled: Option<bool>,
    pub privacy_safe_content: Option<bool>,
    pub include_project_name: Option<bool>,
    pub quiet_hours_enabled: Option<bool>,
    pub quiet_hours_start_minutes: Option<u32>,
    pub quiet_hours_end_minutes: Option<u32>,
    pub quiet_hours_bypass_urgent: Option<bool>,
    pub permission_reminder_ms: Option<u64>,
}

fn apply_settings_update(
    current: &NotificationSettings,
    update: NotificationSettingsUpdate,
) -> Result<NotificationSettings, String> {
    let mut next = current.clone();
    if let Some(value) = update.enabled {
        next.enabled = value;
    }
    if let Some(value) = update.privacy_safe_content {
        next.privacy_safe_content = value;
    }
    if let Some(value) = update.include_project_name {
        next.include_project_name = value;
    }
    if let Some(value) = update.quiet_hours_enabled {
        next.quiet_hours_enabled = value;
    }
    if let Some(value) = update.quiet_hours_start_minutes {
        if value > MAX_QUIET_MINUTES {
            return Err(format!(
                "quiet_hours_start_minutes must be between 0 and {MAX_QUIET_MINUTES}"
            ));
        }
        next.quiet_hours_start_minutes = value;
    }
    if let Some(value) = update.quiet_hours_end_minutes {
        if value > MAX_QUIET_MINUTES {
            return Err(format!(
                "quiet_hours_end_minutes must be between 0 and {MAX_QUIET_MINUTES}"
            ));
        }
        next.quiet_hours_end_minutes = value;
    }
    if let Some(value) = update.quiet_hours_bypass_urgent {
        next.quiet_hours_bypass_urgent = value;
    }
    if let Some(value) = update.permission_reminder_ms {
        if value > MAX_REMINDER_MS {
            return Err(format!(
                "permission_reminder_ms must be at most {MAX_REMINDER_MS}"
            ));
        }
        next.permission_reminder_ms = value;
    }
    Ok(next)
}

pub(crate) async fn persist_notification_settings(
    state: &Arc<AppState>,
    settings: &NotificationSettings,
) -> Result<(), String> {
    if let Some(store) = &state.store {
        let encoded = serde_json::to_string(settings)
            .map_err(|e| format!("serialize notification settings: {e}"))?;
        store.save_app_setting(SETTINGS_KEY, &encoded).await?;
    }
    *state.notification_settings.write().await = settings.clone();
    Ok(())
}

pub(crate) async fn load_persisted_notification_settings(
    store: &crate::store::SqliteStore,
    defaults: NotificationSettings,
) -> NotificationSettings {
    match store.load_app_setting(SETTINGS_KEY).await {
        Ok(Some(raw)) if !raw.trim().is_empty() => match serde_json::from_str(&raw) {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(error = %error, "invalid persisted notification settings; using defaults");
                defaults
            }
        },
        Ok(_) => defaults,
        Err(error) => {
            tracing::warn!(error = %error, "failed to load notification settings; using defaults");
            defaults
        }
    }
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

pub(crate) async fn get_notification_settings(State(state): State<Arc<AppState>>) -> Json<Value> {
    let settings = state.notification_settings.read().await.clone();
    let sessions: Vec<SessionNotificationPrefs> = {
        let prefs = state.session_notification_prefs.read().await;
        let mut values: Vec<SessionNotificationPrefs> = prefs.values().cloned().collect();
        values.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        values
    };
    let provider_configured = state.notifier.is_configured();
    Json(json!({
        "provider": state.notifier.provider_name(),
        "provider_configured": provider_configured,
        "enabled": settings.enabled && provider_configured,
        "settings": settings,
        "sessions": sessions,
    }))
}

pub(crate) async fn put_notification_settings(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
    Json(update): Json<NotificationSettingsUpdate>,
) -> Response {
    let current = state.notification_settings.read().await.clone();
    let next = match apply_settings_update(&current, update) {
        Ok(settings) => settings,
        Err(message) => {
            return error_response(StatusCode::BAD_REQUEST, "invalid_settings", &message)
        }
    };
    if let Err(error) = persist_notification_settings(&state, &next).await {
        tracing::error!(error = %error, "failed to persist notification settings");
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "persistence_failed",
            "failed to persist notification settings",
        );
    }
    state
        .audit(
            "notifications.settings_updated",
            Some(&device),
            None,
            None,
            None,
            Some(json!({
                "enabled": next.enabled,
                "privacy_safe_content": next.privacy_safe_content,
                "include_project_name": next.include_project_name,
                "quiet_hours_enabled": next.quiet_hours_enabled,
                "permission_reminder_ms": next.permission_reminder_ms,
            })),
        )
        .await;
    let provider_configured = state.notifier.is_configured();
    Json(json!({
        "provider": state.notifier.provider_name(),
        "provider_configured": provider_configured,
        "enabled": next.enabled && provider_configured,
        "settings": next,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct SessionNotificationUpdate {
    pub muted: bool,
    #[serde(default = "default_true")]
    pub reminders_enabled: bool,
}

fn default_true() -> bool {
    true
}

pub(crate) async fn put_session_notification_settings(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
    Path(session_id): Path<String>,
    Json(update): Json<SessionNotificationUpdate>,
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
    let prefs = SessionNotificationPrefs {
        session_id: session_id.clone(),
        muted: update.muted,
        reminders_enabled: update.reminders_enabled,
    };
    if let Err(error) = store_session_prefs(&state, &prefs).await {
        tracing::error!(error = %error, session_id = %session_id, "failed to persist session notification prefs");
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "persistence_failed",
            "failed to persist session notification preferences",
        );
    }
    if prefs.muted || !prefs.reminders_enabled {
        cancel_session_reminders(&state, &session_id).await;
    }
    state
        .audit(
            "notifications.session_prefs_updated",
            Some(&device),
            Some(&session_id),
            None,
            None,
            Some(json!({ "muted": prefs.muted, "reminders_enabled": prefs.reminders_enabled })),
        )
        .await;
    Json(json!({ "session": prefs })).into_response()
}

pub(crate) async fn store_session_prefs(
    state: &Arc<AppState>,
    prefs: &SessionNotificationPrefs,
) -> Result<(), String> {
    if let Some(store) = &state.store {
        store.save_session_notification_prefs(prefs).await?;
    }
    state
        .session_notification_prefs
        .write()
        .await
        .insert(prefs.session_id.clone(), prefs.clone());
    Ok(())
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct NotificationListQuery {
    pub limit: Option<i64>,
}

pub(crate) async fn list_notifications(
    State(state): State<Arc<AppState>>,
    Query(query): Query<NotificationListQuery>,
) -> Json<Value> {
    let limit = query.limit.unwrap_or(50).clamp(1, MAX_NOTIFICATION_RETURN);
    let notifications: Vec<NotificationRecord> = if let Some(store) = &state.store {
        store
            .list_notifications(limit)
            .await
            .unwrap_or_else(|error| {
                tracing::error!(error = %error, "failed to list notifications");
                Vec::new()
            })
    } else {
        let ring = state.notification_records.read().await;
        ring.iter().rev().take(limit as usize).cloned().collect()
    };
    Json(json!({ "notifications": notifications }))
}

pub(crate) async fn send_test_notification(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
) -> Response {
    if !state.notifier.is_configured() {
        return error_response(
            StatusCode::CONFLICT,
            "provider_not_configured",
            "Configure ntfy_url and ntfy_topic on the workstation before sending test notifications",
        );
    }
    let now = now_ms();
    let click = deep_link_for("test", None);
    let message = NotificationMessage {
        title: "Claude Remote Control test".to_string(),
        body: "Test notification from Claude Remote Control.".to_string(),
        priority: NotificationPriority::Default,
        tags: vec!["bell".to_string()],
        click_url: None,
        actions: Vec::new(),
    };
    let mut record = NotificationRecord {
        id: 0,
        dedupe_key: format!("test:{}", Uuid::new_v4()),
        session_id: None,
        interaction_id: None,
        kind: "test".to_string(),
        title: message.title.clone(),
        body: message.body.clone(),
        priority: message.priority,
        tags: message.tags.clone(),
        click_url: Some(click),
        actions: Vec::new(),
        status: NotificationDeliveryStatus::Pending,
        attempts: 1,
        created_at: now,
        updated_at: now,
        sent_at: None,
        error: None,
        reason: None,
    };
    let Some(mut stored) = insert_record(&state, record.clone()).await else {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "outbox_failed",
            "failed to record test notification",
        );
    };
    match state.notifier.send(message).await {
        Ok(_) => {
            stored.status = NotificationDeliveryStatus::Sent;
            stored.sent_at = Some(now_ms());
            stored.updated_at = now_ms();
            persist_record(&state, &stored).await;
            state
                .audit(
                    "notifications.test_sent",
                    Some(&device),
                    None,
                    None,
                    None,
                    Some(json!({ "notification_id": stored.id })),
                )
                .await;
            Json(json!({ "ok": true, "notification": stored })).into_response()
        }
        Err(error) => {
            record.status = NotificationDeliveryStatus::Failed;
            record.error = Some(truncate_error(&error));
            record.updated_at = now_ms();
            stored.status = record.status;
            stored.error = record.error.clone();
            stored.updated_at = record.updated_at;
            persist_record(&state, &stored).await;
            state
                .audit(
                    "notifications.test_failed",
                    Some(&device),
                    None,
                    None,
                    None,
                    Some(json!({ "notification_id": stored.id })),
                )
                .await;
            error_response(
                StatusCode::BAD_GATEWAY,
                "notification_delivery_failed",
                &truncate_error(&error),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_hours_windows_cross_midnight() {
        let mut settings = NotificationSettings {
            quiet_hours_enabled: true,
            quiet_hours_start_minutes: 22 * 60,
            quiet_hours_end_minutes: 7 * 60,
            ..NotificationSettings::default()
        };
        assert!(in_quiet_hours(&settings, 23 * 60));
        assert!(in_quiet_hours(&settings, 6 * 60 + 59));
        assert!(!in_quiet_hours(&settings, 7 * 60));
        assert!(!in_quiet_hours(&settings, 12 * 60));
        settings.quiet_hours_start_minutes = 9 * 60;
        settings.quiet_hours_end_minutes = 17 * 60;
        assert!(in_quiet_hours(&settings, 12 * 60));
        assert!(!in_quiet_hours(&settings, 18 * 60));
        settings.quiet_hours_enabled = false;
        assert!(!in_quiet_hours(&settings, 12 * 60));
    }

    #[test]
    fn deep_links_encode_components() {
        assert_eq!(
            deep_link_for("session-1", Some("interaction-2")),
            "claude-remote-control://session/session-1?interaction=interaction-2"
        );
        assert_eq!(
            deep_link_for("a b/c", None),
            "claude-remote-control://session/a%20b%2Fc"
        );
    }

    #[test]
    fn settings_updates_validate_ranges() {
        let current = NotificationSettings::default();
        let next = apply_settings_update(
            &current,
            NotificationSettingsUpdate {
                quiet_hours_start_minutes: Some(23 * 60),
                permission_reminder_ms: Some(5000),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(next.quiet_hours_start_minutes, 23 * 60);
        assert_eq!(next.permission_reminder_ms, 5000);
        assert!(apply_settings_update(
            &current,
            NotificationSettingsUpdate {
                quiet_hours_end_minutes: Some(2000),
                ..Default::default()
            }
        )
        .is_err());
        assert!(apply_settings_update(
            &current,
            NotificationSettingsUpdate {
                permission_reminder_ms: Some(MAX_REMINDER_MS + 1),
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn safe_tool_label_hides_untrusted_text() {
        assert_eq!(safe_tool_label("Bash"), "Bash");
        assert_eq!(safe_tool_label("mcp__demo__tool-1"), "mcp__demo__tool-1");
        assert_eq!(safe_tool_label("secret value with spaces"), "a tool");
        assert_eq!(safe_tool_label(&"x".repeat(65)), "a tool");
        assert_eq!(safe_tool_label("Bash\nrm -rf"), "a tool");
        assert_eq!(safe_tool_label(""), "a tool");
    }

    #[test]
    fn ntfy_provider_validates_configuration() {
        assert!(NtfyProvider::new(
            "not-a-url",
            "topic",
            None,
            None,
            None,
            Duration::from_secs(1)
        )
        .is_err());
        assert!(NtfyProvider::new(
            "http://user:pass@host",
            "topic",
            None,
            None,
            None,
            Duration::from_secs(1)
        )
        .is_err());
        assert!(NtfyProvider::new(
            "http://127.0.0.1:2586",
            "bad topic!",
            None,
            None,
            None,
            Duration::from_secs(1)
        )
        .is_err());
        assert!(NtfyProvider::new(
            "http://127.0.0.1:2586",
            "crc_demo-topic",
            Some("secret"),
            None,
            None,
            Duration::from_secs(1)
        )
        .is_ok());
    }
}
