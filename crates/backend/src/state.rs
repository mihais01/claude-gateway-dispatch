//! Application state, configuration, persistence integration, and shared helpers.

use crate::auth::AuthDevice;
use crate::model::*;
use crate::notifications::{
    load_persisted_notification_settings, notify_for_event, notify_interaction_expired,
    resume_pending_notifications, NoopNotificationProvider, NotificationProvider,
};
use crate::prompts::{PromptSubmitter, UnavailablePromptSubmitter};
use crate::store::SqliteStore;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::path::Path as FsPath;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, watch, Mutex, RwLock};

pub(crate) const MAX_EVENTS: usize = 500;
pub(crate) const MAX_AUDIT_RING: usize = 1000;
const DEDUPE_TTL_MS: u64 = 10 * 60 * 1000;
const MAX_DEDUPE_ENTRIES: usize = 4000;
pub(crate) const MAX_AUDIT_RETURN: i64 = 500;
pub(crate) const MAX_RESUME_EVENTS: i64 = 10_000;

#[derive(Debug, Clone)]
pub struct Config {
    pub interaction_ttl_ms: u64,
    pub pairing_ttl_ms: u64,
    pub prompt_confirm_timeout_ms: u64,
    pub automation_submit_timeout_ms: u64,
    pub event_retention_days: u64,
    pub pairing_rate_limit_attempts: u32,
    pub pairing_rate_limit_window_ms: u64,
    pub pairing_global_rate_limit_attempts: u32,
    pub notifications_enabled: bool,
    pub ntfy_url: Option<String>,
    pub ntfy_topic: Option<String>,
    pub ntfy_token: Option<String>,
    pub ntfy_username: Option<String>,
    pub ntfy_password: Option<String>,
    pub notification_reminder_ms: u64,
    pub notification_quiet_hours_enabled: bool,
    pub notification_quiet_hours_start_minutes: u32,
    pub notification_quiet_hours_end_minutes: u32,
    pub notification_privacy_safe_content: bool,
    pub notification_include_project_name: bool,
    pub notification_quiet_hours_bypass_urgent: bool,
    pub notification_max_attempts: u32,
    pub notification_retry_base_ms: u64,
    pub uploads_dir: Option<std::path::PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interaction_ttl_ms: 120_000,
            pairing_ttl_ms: 300_000,
            prompt_confirm_timeout_ms: 15_000,
            automation_submit_timeout_ms: 20_000,
            event_retention_days: 30,
            pairing_rate_limit_attempts: 10,
            pairing_rate_limit_window_ms: 300_000,
            pairing_global_rate_limit_attempts: 100,
            notifications_enabled: true,
            ntfy_url: None,
            ntfy_topic: None,
            ntfy_token: None,
            ntfy_username: None,
            ntfy_password: None,
            notification_reminder_ms: 60_000,
            notification_quiet_hours_enabled: false,
            notification_quiet_hours_start_minutes: 22 * 60,
            notification_quiet_hours_end_minutes: 7 * 60,
            notification_privacy_safe_content: true,
            notification_include_project_name: false,
            notification_quiet_hours_bypass_urgent: true,
            notification_max_attempts: 3,
            notification_retry_base_ms: 1000,
            uploads_dir: None,
        }
    }
}

impl Config {
    pub fn default_notification_settings(&self) -> NotificationSettings {
        NotificationSettings {
            enabled: self.notifications_enabled,
            privacy_safe_content: self.notification_privacy_safe_content,
            include_project_name: self.notification_include_project_name,
            quiet_hours_enabled: self.notification_quiet_hours_enabled,
            quiet_hours_start_minutes: self.notification_quiet_hours_start_minutes,
            quiet_hours_end_minutes: self.notification_quiet_hours_end_minutes,
            quiet_hours_bypass_urgent: self.notification_quiet_hours_bypass_urgent,
            permission_reminder_ms: self.notification_reminder_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InteractionDecision {
    pub status: InteractionStatus,
    pub message: Option<String>,
    pub answers: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct DeviceRecord {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub last_seen_at: u64,
    pub token_hash: String,
}

impl DeviceRecord {
    pub fn public(&self) -> PublicDevice {
        PublicDevice {
            id: self.id.clone(),
            name: self.name.clone(),
            created_at: self.created_at,
            last_seen_at: self.last_seen_at,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PairingChallenge {
    pub code: String,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionCreationOutcome {
    Pending,
    Created(String),
}

#[derive(Debug, Clone)]
pub(crate) struct SessionCreationRecord {
    pub id: String,
    pub client_request_id: Option<String>,
    pub outcome: SessionCreationOutcome,
    pub detail: Option<String>,
    pub created_at: u64,
}

pub(crate) struct Inner {
    pub sessions: HashMap<String, Session>,
    pub events: VecDeque<Event>,
    pub seq: u64,
}

pub struct AppState {
    pub(crate) inner: RwLock<Inner>,
    pub(crate) tx: broadcast::Sender<Event>,
    pub(crate) config: Config,
    pub(crate) interactions: RwLock<HashMap<String, Interaction>>,
    pub(crate) waiters: Mutex<HashMap<String, watch::Sender<Option<InteractionDecision>>>>,
    pub(crate) devices: RwLock<HashMap<String, DeviceRecord>>,
    pub(crate) pairing: RwLock<HashMap<String, PairingChallenge>>,
    pub(crate) prompts: RwLock<HashMap<String, PromptRecord>>,
    pub(crate) revocations: broadcast::Sender<String>,
    pub(crate) submitter: Arc<dyn PromptSubmitter>,
    pub(crate) store: Option<Arc<SqliteStore>>,
    pub(crate) hook_dedupe: RwLock<HashMap<String, (u64, u64)>>,
    pub(crate) pair_failures: Mutex<HashMap<IpAddr, VecDeque<u64>>>,
    pub(crate) pair_global_failures: Mutex<VecDeque<u64>>,
    pub(crate) pair_attempt_lock: Mutex<()>,
    pub(crate) audit: RwLock<VecDeque<AuditEntry>>,
    pub(crate) next_audit_id: AtomicI64,
    pub(crate) started_at_ms: u64,
    pub(crate) notifier: Arc<dyn NotificationProvider>,
    pub(crate) notification_settings: RwLock<NotificationSettings>,
    pub(crate) session_notification_prefs: RwLock<HashMap<String, SessionNotificationPrefs>>,
    pub(crate) notification_records: RwLock<VecDeque<NotificationRecord>>,
    pub(crate) notification_dedupe: RwLock<HashSet<String>>,
    pub(crate) next_notification_id: AtomicI64,
    pub(crate) notification_reminders: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    pub(crate) title_cache: Mutex<HashMap<String, crate::titles::TitleCacheEntry>>,
    pub(crate) session_create_lock: Mutex<()>,
    pub(crate) session_creations: Mutex<HashMap<String, SessionCreationRecord>>,
}

pub fn new_state() -> (Arc<AppState>, broadcast::Receiver<Event>) {
    new_state_with(Config::default(), Arc::new(UnavailablePromptSubmitter))
}

pub fn new_state_with(
    config: Config,
    submitter: Arc<dyn PromptSubmitter>,
) -> (Arc<AppState>, broadcast::Receiver<Event>) {
    new_state_with_notifications(config, submitter, Arc::new(NoopNotificationProvider))
}

pub fn new_state_with_notifications(
    config: Config,
    submitter: Arc<dyn PromptSubmitter>,
    notifier: Arc<dyn NotificationProvider>,
) -> (Arc<AppState>, broadcast::Receiver<Event>) {
    let notification_settings = config.default_notification_settings();
    let (tx, rx) = broadcast::channel(256);
    let (revocations, _rev_rx) = broadcast::channel(64);
    (
        Arc::new(AppState {
            inner: RwLock::new(Inner {
                sessions: HashMap::new(),
                events: VecDeque::new(),
                seq: 0,
            }),
            tx,
            config,
            interactions: RwLock::new(HashMap::new()),
            waiters: Mutex::new(HashMap::new()),
            devices: RwLock::new(HashMap::new()),
            pairing: RwLock::new(HashMap::new()),
            prompts: RwLock::new(HashMap::new()),
            revocations,
            submitter,
            store: None,
            hook_dedupe: RwLock::new(HashMap::new()),
            pair_failures: Mutex::new(HashMap::new()),
            pair_global_failures: Mutex::new(VecDeque::new()),
            pair_attempt_lock: Mutex::new(()),
            audit: RwLock::new(VecDeque::new()),
            next_audit_id: AtomicI64::new(1),
            started_at_ms: now_ms(),
            notifier,
            notification_settings: RwLock::new(notification_settings),
            session_notification_prefs: RwLock::new(HashMap::new()),
            notification_records: RwLock::new(VecDeque::new()),
            notification_dedupe: RwLock::new(HashSet::new()),
            next_notification_id: AtomicI64::new(1),
            notification_reminders: Mutex::new(HashMap::new()),
            title_cache: Mutex::new(HashMap::new()),
            session_create_lock: Mutex::new(()),
            session_creations: Mutex::new(HashMap::new()),
        }),
        rx,
    )
}

/// Opens (or creates) a SQLite database, runs migrations, rehydrates runtime
/// state, and applies crash-recovery rules:
/// - pending interactions become EXPIRED (their blocked hook connection is gone);
/// - non-terminal prompts become DELIVERY_UNCERTAIN (never auto-resend);
/// - active sessions become DISCONNECTED until new hook activity arrives.
pub async fn open_persistent_state(
    config: Config,
    submitter: Arc<dyn PromptSubmitter>,
    database_path: &FsPath,
) -> Result<(Arc<AppState>, broadcast::Receiver<Event>), String> {
    open_persistent_state_with_notifications(
        config,
        submitter,
        Arc::new(NoopNotificationProvider),
        database_path,
    )
    .await
}

pub async fn open_persistent_state_with_notifications(
    config: Config,
    submitter: Arc<dyn PromptSubmitter>,
    notifier: Arc<dyn NotificationProvider>,
    database_path: &FsPath,
) -> Result<(Arc<AppState>, broadcast::Receiver<Event>), String> {
    let store = SqliteStore::connect(database_path).await?;
    let now = now_ms();
    if config.event_retention_days > 0 {
        let cutoff = now.saturating_sub(config.event_retention_days * 86_400_000);
        if let Err(error) = store.prune_events(cutoff).await {
            tracing::warn!(error = %error, "event retention prune failed");
        }
    }
    if let Err(error) = store.prune_dedupe(now.saturating_sub(DEDUPE_TTL_MS)).await {
        tracing::warn!(error = %error, "hook dedupe prune failed");
    }
    let _ = store.delete_expired_pairing(now).await;
    let notification_defaults = config.default_notification_settings();
    let notification_settings =
        load_persisted_notification_settings(&store, notification_defaults).await;
    let session_notification_prefs: HashMap<String, SessionNotificationPrefs> = store
        .load_session_notification_prefs()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|prefs| (prefs.session_id.clone(), prefs))
        .collect();
    let loaded = store.load_all().await?;

    let (tx, rx) = broadcast::channel(256);
    let (revocations, _rev_rx) = broadcast::channel(64);
    let sessions: HashMap<String, Session> = loaded
        .sessions
        .into_iter()
        .map(|session| (session.id.clone(), session))
        .collect();
    let events: VecDeque<Event> = loaded.events.into_iter().collect();
    let interactions: HashMap<String, Interaction> = loaded
        .interactions
        .into_iter()
        .map(|interaction| (interaction.id.clone(), interaction))
        .collect();
    let prompts: HashMap<String, PromptRecord> = loaded
        .prompts
        .into_iter()
        .map(|prompt| (prompt.id.clone(), prompt))
        .collect();
    let devices: HashMap<String, DeviceRecord> = loaded
        .devices
        .into_iter()
        .map(|device| (device.id.clone(), device))
        .collect();
    let pairing: HashMap<String, PairingChallenge> = loaded
        .pairing
        .into_iter()
        .filter(|challenge| challenge.expires_at > now)
        .map(|challenge| {
            let key: String = challenge
                .code
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_uppercase();
            (key, challenge)
        })
        .collect();

    let state = Arc::new(AppState {
        inner: RwLock::new(Inner {
            sessions,
            events,
            seq: loaded.max_seq,
        }),
        tx,
        config,
        interactions: RwLock::new(interactions),
        waiters: Mutex::new(HashMap::new()),
        devices: RwLock::new(devices),
        pairing: RwLock::new(pairing),
        prompts: RwLock::new(prompts),
        revocations,
        submitter,
        store: Some(store),
        hook_dedupe: RwLock::new(HashMap::new()),
        pair_failures: Mutex::new(HashMap::new()),
        pair_global_failures: Mutex::new(VecDeque::new()),
        pair_attempt_lock: Mutex::new(()),
        audit: RwLock::new(loaded.audit.into()),
        next_audit_id: AtomicI64::new(loaded.audit_max_id + 1),
        started_at_ms: now,
        notifier,
        notification_settings: RwLock::new(notification_settings),
        session_notification_prefs: RwLock::new(session_notification_prefs),
        notification_records: RwLock::new(VecDeque::new()),
        notification_dedupe: RwLock::new(HashSet::new()),
        next_notification_id: AtomicI64::new(1),
        notification_reminders: Mutex::new(HashMap::new()),
        title_cache: Mutex::new(HashMap::new()),
        session_create_lock: Mutex::new(()),
        session_creations: Mutex::new(HashMap::new()),
    });

    recover_persisted_state(&state).await;
    resume_pending_notifications(&state).await;
    Ok((state, rx))
}

async fn recover_persisted_state(state: &Arc<AppState>) {
    let now = now_ms();

    // Pending interactions cannot be resolved by their original waiting hook after restart.
    let pending_interactions: Vec<Interaction> = {
        let mut map = state.interactions.write().await;
        let mut updated = Vec::new();
        for interaction in map.values_mut() {
            if interaction.status == InteractionStatus::Pending {
                interaction.status = InteractionStatus::Expired;
                interaction.resolved_at = Some(now);
                updated.push(interaction.clone());
            }
        }
        updated
    };
    for interaction in pending_interactions {
        if let Err(error) = state.save_interaction(&interaction).await {
            tracing::error!(error = %error, interaction_id = %interaction.id, "recovery: failed to persist expired interaction");
        }
        clear_session_pending_on_recovery(state, &interaction.session_id, &interaction.id).await;
        state
            .audit(
                "interaction.expired_on_recovery",
                None,
                Some(&interaction.session_id),
                Some(&interaction.id),
                None,
                Some(serde_json::json!({ "reason": "backend_restart" })),
            )
            .await;
        let _ = state
            .emit(
                &interaction.session_id,
                "InteractionExpired",
                "Permission request expired after backend restart".to_string(),
                Some(serde_json::json!({
                    "interaction_id": interaction.id,
                    "kind": interaction.kind,
                    "tool": interaction.tool_name,
                    "reason": "backend_restart",
                })),
            )
            .await;
        notify_interaction_expired(state, &interaction).await;
    }

    // In-flight prompts became unconfirmable when the backend stopped.
    let unsettled_prompts: Vec<PromptRecord> = {
        let mut map = state.prompts.write().await;
        let mut updated = Vec::new();
        for prompt in map.values_mut() {
            if !prompt.status.is_terminal() {
                prompt.status = PromptStatus::DeliveryUncertain;
                prompt.updated_at = now;
                prompt.detail = Some("backend restarted before delivery was confirmed".to_string());
                updated.push(prompt.clone());
            }
        }
        updated
    };
    for prompt in unsettled_prompts {
        if let Err(error) = state.save_prompt(&prompt).await {
            tracing::error!(error = %error, prompt_id = %prompt.id, "recovery: failed to persist uncertain prompt");
        }
        state
            .audit(
                "prompt.delivery_uncertain_on_recovery",
                None,
                Some(&prompt.session_id),
                None,
                Some(&prompt.id),
                Some(serde_json::json!({ "reason": "backend_restart" })),
            )
            .await;
        let _ = state
            .emit(
                &prompt.session_id,
                "PromptDeliveryUncertain",
                format!(
                    "Delivery unconfirmed after backend restart: {}",
                    preview(&prompt.prompt, 100)
                ),
                Some(serde_json::json!({
                    "prompt_id": prompt.id,
                    "status": "DELIVERY_UNCERTAIN",
                    "reason": "backend_restart",
                })),
            )
            .await;
    }

    // Active sessions become DISCONNECTED until a new hook event arrives.
    let active_sessions: Vec<String> = {
        let inner = state.inner.read().await;
        inner
            .sessions
            .values()
            .filter(|session| {
                matches!(
                    session.state,
                    SessionState::Starting
                        | SessionState::Running
                        | SessionState::WaitingForPermission
                        | SessionState::WaitingForUserInput
                        | SessionState::WaitingForPlanApproval
                )
            })
            .map(|session| session.id.clone())
            .collect()
    };
    for session_id in active_sessions {
        let session_snapshot = {
            let mut inner = state.inner.write().await;
            match inner.sessions.get_mut(&session_id) {
                Some(session) => {
                    let previous = session.state;
                    let next = SessionState::Disconnected;
                    if !previous.can_transition_to(next) {
                        tracing::warn!(%session_id, ?previous, "recovery transition outside state graph");
                    }
                    session.state = next;
                    session.pending_interaction = None;
                    Some(session.clone())
                }
                None => None,
            }
        };
        if let Some(session) = session_snapshot {
            if let Err(error) = state.save_session(&session).await {
                tracing::error!(error = %error, session_id = %session_id, "recovery: failed to persist disconnected session");
            }
            state
                .audit(
                    "session.disconnected_on_recovery",
                    None,
                    Some(&session_id),
                    None,
                    None,
                    Some(serde_json::json!({ "reason": "backend_restart" })),
                )
                .await;
            let event = state
                .emit(
                    &session_id,
                    "SessionDisconnected",
                    "Backend restarted; awaiting new hook activity".to_string(),
                    Some(serde_json::json!({ "reason": "backend_restart" })),
                )
                .await;
            notify_for_event(state, &event).await;
        }
    }

    tracing::info!("persistent state recovered");
}

async fn clear_session_pending_on_recovery(
    state: &Arc<AppState>,
    session_id: &str,
    interaction_id: &str,
) {
    let mut inner = state.inner.write().await;
    if let Some(session) = inner.sessions.get_mut(session_id) {
        if session
            .pending_interaction
            .as_ref()
            .is_some_and(|p| p.id == interaction_id)
        {
            session.pending_interaction = None;
        }
    }
}

impl AppState {
    /// Records an event in the ring buffer, persists it, and broadcasts it.
    pub(crate) async fn emit(
        &self,
        session_id: &str,
        kind: &str,
        summary: String,
        detail: Option<Value>,
    ) -> Event {
        let event = {
            let mut inner = self.inner.write().await;
            let seq = inner.seq + 1;
            inner.seq = seq;
            let event = Event {
                seq,
                ts_ms: now_ms(),
                session_id: session_id.to_string(),
                kind: kind.to_string(),
                summary,
                detail,
            };
            inner.events.push_back(event.clone());
            while inner.events.len() > MAX_EVENTS {
                inner.events.pop_front();
            }
            event
        };
        self.publish_event(event.clone()).await;
        event
    }

    /// Persists an event produced under the inner lock and broadcasts it.
    pub(crate) async fn publish_event(&self, event: Event) {
        if let Some(store) = &self.store {
            if let Err(error) = store.insert_event(&event).await {
                tracing::error!(error = %error, seq = event.seq, "failed to persist event");
            }
        }
        let _ = self.tx.send(event);
    }

    pub(crate) async fn save_session(&self, session: &Session) -> Result<(), String> {
        match &self.store {
            Some(store) => store.save_session(session).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn update_session_title(
        &self,
        session_id: &str,
        title: &str,
    ) -> Result<(), String> {
        match &self.store {
            Some(store) => store.update_session_title(session_id, title).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn save_interaction(&self, interaction: &Interaction) -> Result<(), String> {
        match &self.store {
            Some(store) => store.save_interaction(interaction).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn update_pending_interaction_title(
        &self,
        interaction_id: &str,
        title: &str,
    ) -> Result<(), String> {
        match &self.store {
            Some(store) => {
                store
                    .update_pending_interaction_title(interaction_id, title)
                    .await
            }
            None => Ok(()),
        }
    }

    pub(crate) async fn save_prompt(&self, prompt: &PromptRecord) -> Result<(), String> {
        match &self.store {
            Some(store) => store.save_prompt(prompt).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn save_device(&self, device: &DeviceRecord) -> Result<(), String> {
        match &self.store {
            Some(store) => store.save_device(device).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn delete_device(&self, id: &str) -> Result<(), String> {
        match &self.store {
            Some(store) => store.delete_device(id).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn update_device_last_seen(
        &self,
        id: &str,
        last_seen_at: u64,
    ) -> Result<bool, String> {
        match &self.store {
            Some(store) => store.update_device_last_seen(id, last_seen_at).await,
            None => Ok(true),
        }
    }

    pub(crate) async fn save_pairing(
        &self,
        key: &str,
        challenge: &PairingChallenge,
    ) -> Result<(), String> {
        match &self.store {
            Some(store) => store.save_pairing(key, challenge).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn delete_pairing(&self, key: &str) -> Result<(), String> {
        match &self.store {
            Some(store) => store.delete_pairing(key).await,
            None => Ok(()),
        }
    }

    /// Returns events for a resumable cursor, using SQLite when available so
    /// clients can recover events older than the in-memory ring.
    pub(crate) async fn events_for_resume(&self, since: Option<u64>) -> Vec<Event> {
        if let Some(store) = &self.store {
            let result = match since {
                Some(seq) => store.events_since(seq, MAX_RESUME_EVENTS).await,
                None => store.recent_events(50).await,
            };
            match result {
                Ok(events) => return events,
                Err(error) => {
                    tracing::error!(error = %error, "failed to load persisted event backlog");
                }
            }
        }
        let inner = self.inner.read().await;
        match since {
            Some(seq) => inner
                .events
                .iter()
                .filter(|event| event.seq > seq)
                .cloned()
                .collect(),
            None => inner
                .events
                .iter()
                .rev()
                .take(50)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
        }
    }

    pub(crate) async fn hook_dedupe_lookup(&self, key: &str) -> Option<u64> {
        let now = now_ms();
        let min_seen = now.saturating_sub(DEDUPE_TTL_MS);
        {
            let map = self.hook_dedupe.read().await;
            if let Some((seq, seen_at)) = map.get(key) {
                if *seen_at >= min_seen {
                    return Some(*seq);
                }
            }
        }
        if let Some(store) = &self.store {
            match store.dedupe_lookup(key, min_seen).await {
                Ok(Some(seq)) => {
                    let mut map = self.hook_dedupe.write().await;
                    map.insert(key.to_string(), (seq, now));
                    return Some(seq);
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(error = %error, "hook dedupe lookup failed"),
            }
        }
        None
    }

    pub(crate) async fn hook_dedupe_record(&self, key: &str, seq: u64) {
        let now = now_ms();
        {
            let mut map = self.hook_dedupe.write().await;
            if map.len() >= MAX_DEDUPE_ENTRIES {
                let min_seen = now.saturating_sub(DEDUPE_TTL_MS);
                map.retain(|_, (_, seen_at)| *seen_at >= min_seen);
            }
            map.insert(key.to_string(), (seq, now));
        }
        if let Some(store) = &self.store {
            if let Err(error) = store.save_dedupe(key, seq, now).await {
                tracing::warn!(error = %error, "hook dedupe persist failed");
            }
        }
    }

    pub(crate) async fn audit(
        &self,
        action: &str,
        actor: Option<&AuthDevice>,
        session_id: Option<&str>,
        interaction_id: Option<&str>,
        prompt_id: Option<&str>,
        detail: Option<Value>,
    ) {
        let mut entry = AuditEntry {
            id: 0,
            ts_ms: now_ms(),
            action: action.to_string(),
            actor_device_id: actor.map(|a| a.id.clone()),
            actor_device_name: actor.map(|a| a.name.clone()),
            session_id: session_id.map(str::to_string),
            interaction_id: interaction_id.map(str::to_string),
            prompt_id: prompt_id.map(str::to_string),
            detail,
        };
        let mut persisted = false;
        if let Some(store) = &self.store {
            match store.insert_audit(&entry).await {
                Ok(id) => {
                    entry.id = id;
                    persisted = true;
                }
                Err(error) => {
                    tracing::error!(error = %error, action, "failed to persist audit entry")
                }
            }
        }
        if !persisted {
            entry.id = self.next_audit_id.fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut ring = self.audit.write().await;
            ring.push_back(entry);
            while ring.len() > MAX_AUDIT_RING {
                ring.pop_front();
            }
        }
        tracing::info!(
            action,
            actor = actor.map(|a| a.name.as_str()).unwrap_or("system"),
            session_id,
            interaction_id,
            prompt_id,
            "audit"
        );
    }

    pub(crate) async fn audit_entries(&self, limit: i64) -> Vec<AuditEntry> {
        let limit = limit.clamp(1, MAX_AUDIT_RETURN);
        if let Some(store) = &self.store {
            match store.list_audit(limit).await {
                Ok(entries) => return entries,
                Err(error) => tracing::error!(error = %error, "failed to query audit log"),
            }
        }
        let ring = self.audit.read().await;
        ring.iter().rev().take(limit as usize).cloned().collect()
    }

    pub(crate) fn uptime_ms(&self) -> u64 {
        now_ms().saturating_sub(self.started_at_ms)
    }

    /// Prunes expired events and hook dedupe entries according to retention config.
    pub async fn prune_expired_data(&self) -> (u64, u64) {
        let Some(store) = &self.store else {
            return (0, 0);
        };
        let now = now_ms();
        let mut events_pruned = 0;
        if self.config.event_retention_days > 0 {
            let cutoff = now.saturating_sub(self.config.event_retention_days * 86_400_000);
            match store.prune_events(cutoff).await {
                Ok(count) => events_pruned = count,
                Err(error) => tracing::error!(error = %error, "failed to prune old events"),
            }
        }
        let dedupe_pruned = match store.prune_dedupe(now.saturating_sub(DEDUPE_TTL_MS)).await {
            Ok(count) => count,
            Err(error) => {
                tracing::error!(error = %error, "failed to prune hook dedupe entries");
                0
            }
        };
        if self.config.event_retention_days > 0 {
            let cutoff = now.saturating_sub(self.config.event_retention_days * 86_400_000);
            if let Err(error) = store.prune_notifications(cutoff).await {
                tracing::error!(error = %error, "failed to prune notification outbox");
            }
        }
        (events_pruned, dedupe_pruned)
    }

    /// Closes the database pool during graceful shutdown.
    pub async fn close_store(&self) {
        if let Some(store) = &self.store {
            store.close().await;
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn preview(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max_chars).collect();
    out.push('…');
    out
}

pub(crate) fn project_name(cwd: &str) -> String {
    FsPath::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("unknown-project")
        .to_string()
}

pub(crate) fn str_field<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(Value::as_str)
}

pub(crate) fn tool_summary(tool: &str, input: &Value) -> String {
    let detail = match tool {
        "Bash" | "BashOutput" => input.get("command").and_then(Value::as_str),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
            input.get("file_path").and_then(Value::as_str)
        }
        "Glob" | "Grep" => input.get("pattern").and_then(Value::as_str),
        "WebFetch" => input.get("url").and_then(Value::as_str),
        "WebSearch" => input.get("query").and_then(Value::as_str),
        "AskUserQuestion" => input
            .get("questions")
            .and_then(Value::as_array)
            .and_then(|questions| questions.first())
            .and_then(|question| question.get("question"))
            .and_then(Value::as_str),
        "ExitPlanMode" => input
            .get("plan")
            .and_then(Value::as_str)
            .or_else(|| input.get("planFilePath").and_then(Value::as_str)),
        _ => input
            .as_object()
            .and_then(|m| m.values().find_map(Value::as_str)),
    };
    match detail {
        Some(d) => format!("{tool}: {}", preview(d, 100)),
        None => tool.to_string(),
    }
}

pub(crate) fn remaining_ms(deadline_ms: u64, now: u64) -> Duration {
    Duration::from_millis(deadline_ms.saturating_sub(now))
}
