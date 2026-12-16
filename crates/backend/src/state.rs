//! Application state, configuration, and shared helpers.

use crate::model::*;
use crate::prompts::{PromptSubmitter, UnavailablePromptSubmitter};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    path::Path as FsPath,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, watch, Mutex, RwLock};

pub(crate) const MAX_EVENTS: usize = 500;

#[derive(Debug, Clone)]
pub struct Config {
    pub interaction_ttl_ms: u64,
    pub pairing_ttl_ms: u64,
    pub prompt_confirm_timeout_ms: u64,
    pub automation_submit_timeout_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interaction_ttl_ms: 120_000,
            pairing_ttl_ms: 300_000,
            prompt_confirm_timeout_ms: 15_000,
            automation_submit_timeout_ms: 20_000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InteractionDecision {
    pub status: InteractionStatus,
    pub message: Option<String>,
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
}

pub fn new_state() -> (Arc<AppState>, broadcast::Receiver<Event>) {
    new_state_with(Config::default(), Arc::new(UnavailablePromptSubmitter))
}

pub fn new_state_with(
    config: Config,
    submitter: Arc<dyn PromptSubmitter>,
) -> (Arc<AppState>, broadcast::Receiver<Event>) {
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
        }),
        rx,
    )
}

impl AppState {
    /// Records an event in the ring buffer and broadcasts it to SSE subscribers.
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
        let _ = self.tx.send(event.clone());
        event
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
