//! Step 1 demo backend library for Claude Remote Control.
//!
//! Scope (deliberately small): receive Claude Code hook events over loopback
//! HTTP from `crc-hook`, track in-memory session state, and stream live updates
//! to a read-only web dashboard over SSE. Persistence, auth, pairing, remote
//! prompt submission and remote permission resolution arrive in later steps.

use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    net::SocketAddr,
    path::Path as FsPath,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, RwLock};
use tokio_stream::{
    wrappers::{errors::BroadcastStreamRecvError, BroadcastStream},
    Stream, StreamExt,
};

const MAX_EVENTS: usize = 500;

#[allow(dead_code)] // Full FR-02 state vocabulary; producers land as integration steps progress.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionState {
    Starting,
    Idle,
    Running,
    WaitingForPermission,
    WaitingForUserInput,
    WaitingForPlanApproval,
    Completed,
    Failed,
    Interrupted,
    Disconnected,
    Closed,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
struct PendingInteraction {
    id: String,
    kind: String,
    tool_name: String,
    summary: String,
    created_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    id: String,
    title: String,
    project: String,
    cwd: String,
    state: SessionState,
    created_at: u64,
    last_activity: u64,
    last_prompt: String,
    last_assistant: String,
    current_tool: Option<String>,
    pending_interaction: Option<PendingInteraction>,
    #[serde(skip_serializing)]
    transcript_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub seq: u64,
    pub ts_ms: u64,
    pub session_id: String,
    pub kind: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

struct Inner {
    sessions: HashMap<String, Session>,
    events: VecDeque<Event>,
    seq: u64,
}

pub struct AppState {
    inner: RwLock<Inner>,
    tx: broadcast::Sender<Event>,
}

pub fn new_state() -> (Arc<AppState>, broadcast::Receiver<Event>) {
    let (tx, rx) = broadcast::channel(256);
    (
        Arc::new(AppState {
            inner: RwLock::new(Inner {
                sessions: HashMap::new(),
                events: VecDeque::new(),
                seq: 0,
            }),
            tx,
        }),
        rx,
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn preview(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn project_name(cwd: &str) -> String {
    FsPath::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("unknown-project")
        .to_string()
}

fn str_field<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(Value::as_str)
}

fn tool_summary(tool: &str, input: &Value) -> String {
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

async fn ingest_hook(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(payload): Json<Value>,
) -> Response {
    // Hook ingestion is a local-only interface: never reachable from the network.
    if !addr.ip().is_loopback() {
        return (StatusCode::FORBIDDEN, "hook ingest is loopback-only").into_response();
    }

    let Some(session_id) = str_field(&payload, "session_id").filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, "missing session_id").into_response();
    };
    let Some(hook_event) = str_field(&payload, "hook_event_name").filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, "missing hook_event_name").into_response();
    };

    let now = now_ms();
    let cwd = str_field(&payload, "cwd").unwrap_or("").to_string();
    let transcript_path = str_field(&payload, "transcript_path")
        .unwrap_or("")
        .to_string();
    let session_id = session_id.to_string();
    let hook_event = hook_event.to_string();

    let mut inner = state.inner.write().await;
    if !inner.sessions.contains_key(&session_id) {
        let project = project_name(&cwd);
        inner.sessions.insert(
            session_id.clone(),
            Session {
                id: session_id.clone(),
                title: project.clone(),
                project,
                cwd: cwd.clone(),
                state: SessionState::Starting,
                created_at: now,
                last_activity: now,
                last_prompt: String::new(),
                last_assistant: String::new(),
                current_tool: None,
                pending_interaction: None,
                transcript_path: transcript_path.clone(),
            },
        );
    }
    let seq = inner.seq + 1;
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
        if session.transcript_path.is_empty() && !transcript_path.is_empty() {
            session.transcript_path = transcript_path;
        }

        match hook_event.as_str() {
            "SessionStart" => {
                let source = str_field(&payload, "source").unwrap_or("unknown");
                session.state = SessionState::Idle;
                kind = "SessionStarted".into();
                summary = format!("Session started ({source})");
                detail = Some(json!({ "source": source }));
            }
            "UserPromptSubmit" => {
                let prompt = str_field(&payload, "prompt").unwrap_or("");
                session.state = SessionState::Running;
                session.last_prompt = prompt.to_string();
                session.last_assistant.clear();
                session.current_tool = None;
                session.pending_interaction = None;
                if session.title == session.project || session.title.is_empty() {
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
            }
            "PreToolUse" => {
                let tool = str_field(&payload, "tool_name").unwrap_or("unknown");
                let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
                let sum = tool_summary(tool, &input);
                session.state = SessionState::Running;
                session.current_tool = Some(tool.to_string());
                kind = "ToolExecutionStarted".into();
                summary = sum;
                detail = Some(json!({
                    "tool": tool,
                    "tool_use_id": str_field(&payload, "tool_use_id"),
                    "input": input,
                }));
            }
            "PostToolUse" => {
                let tool = str_field(&payload, "tool_name").unwrap_or("unknown");
                let duration = payload.get("duration_ms").and_then(Value::as_u64);
                session.state = SessionState::Running;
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
                session.state = SessionState::Running;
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
                let interaction_id = format!("perm-{seq}");
                session.state = SessionState::WaitingForPermission;
                session.pending_interaction = Some(PendingInteraction {
                    id: interaction_id.clone(),
                    kind: "permission".into(),
                    tool_name: tool.to_string(),
                    summary: sum.clone(),
                    created_at: now,
                });
                kind = "PermissionRequested".into();
                summary = sum;
                detail = Some(json!({
                    "interaction_id": interaction_id,
                    "tool": tool,
                    "tool_use_id": str_field(&payload, "tool_use_id"),
                    "input": input,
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
                session.state = SessionState::Completed;
                session.current_tool = None;
                session.pending_interaction = None;
                session.last_assistant = message.to_string();
                kind = "AssistantTurnCompleted".into();
                summary = if message.is_empty() {
                    "Turn completed".into()
                } else {
                    preview(message, 140)
                };
                detail = Some(json!({ "last_assistant_message": message }));
            }
            "StopFailure" => {
                let error = str_field(&payload, "error")
                    .or_else(|| str_field(&payload, "reason"))
                    .unwrap_or("session stopped with an error");
                session.state = SessionState::Failed;
                session.current_tool = None;
                session.pending_interaction = None;
                kind = "SessionFailed".into();
                summary = preview(error, 140);
                detail = Some(json!({ "error": error }));
            }
            "TaskCompleted" => {
                let task = payload
                    .get("task")
                    .and_then(|t| t.get("subject"))
                    .and_then(Value::as_str)
                    .unwrap_or("Task completed");
                kind = "TaskCompleted".into();
                summary = preview(task, 140);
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
                session.state = SessionState::Closed;
                session.current_tool = None;
                session.pending_interaction = None;
                kind = "SessionEnded".into();
                summary = format!("Session ended ({reason})");
                detail = Some(json!({ "reason": reason }));
            }
            _ => {
                if session.state == SessionState::Starting {
                    session.state = SessionState::Unknown;
                }
                kind = "HookReceived".into();
                summary = hook_event.clone();
            }
        }
    }

    let event = Event {
        seq,
        ts_ms: now,
        session_id,
        kind,
        summary,
        detail,
    };
    inner.events.push_back(event.clone());
    while inner.events.len() > MAX_EVENTS {
        inner.events.pop_front();
    }
    drop(inner);

    let _ = state.tx.send(event);
    (StatusCode::OK, Json(json!({ "ok": true, "seq": seq }))).into_response()
}

#[derive(Deserialize)]
struct EventsQuery {
    since: Option<u64>,
}

async fn sse_events(
    State(state): State<Arc<AppState>>,
    Query(query): Query<EventsQuery>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let header_since = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let since = query.since.or(header_since);

    // Subscribe before snapshotting so events that arrive during the snapshot
    // are not lost; the client deduplicates by sequence number.
    let rx = state.tx.subscribe();
    let (snapshot_json, cursor) = {
        let inner = state.inner.read().await;
        let mut sessions: Vec<Session> = inner.sessions.values().cloned().collect();
        sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
        let backlog: Vec<Event> = match since {
            Some(s) => inner.events.iter().filter(|e| e.seq > s).cloned().collect(),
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
        };
        let snapshot = json!({
            "sessions": sessions,
            "events": backlog,
            "cursor": inner.seq,
        });
        (snapshot.to_string(), inner.seq)
    };

    let initial = tokio_stream::once(Ok(SseEvent::default()
        .event("snapshot")
        .data(snapshot_json)));
    let live = BroadcastStream::new(rx).filter_map(move |msg| match msg {
        Ok(ev) if ev.seq > cursor => {
            let data = serde_json::to_string(&ev).unwrap_or_default();
            Some(Ok(SseEvent::default()
                .id(ev.seq.to_string())
                .event("event")
                .data(data)))
        }
        Ok(_) => None,
        Err(BroadcastStreamRecvError::Lagged(missed)) => Some(Ok(SseEvent::default()
            .event("resync")
            .data(json!({ "missed": missed }).to_string()))),
    });

    Sse::new(initial.chain(live)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

async fn dashboard() -> Html<&'static str> {
    Html(include_str!("dashboard.html"))
}

async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "claude-remote-control-demo",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn list_sessions(State(state): State<Arc<AppState>>) -> Json<Value> {
    let inner = state.inner.read().await;
    let mut sessions: Vec<Session> = inner.sessions.values().cloned().collect();
    sessions.sort_by_key(|a| std::cmp::Reverse(a.last_activity));
    Json(json!({ "sessions": sessions, "cursor": inner.seq }))
}

async fn get_session(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let inner = state.inner.read().await;
    match inner.sessions.get(&id) {
        Some(session) => Json(json!({ "session": session })).into_response(),
        None => (StatusCode::NOT_FOUND, "session not found").into_response(),
    }
}

pub fn build_router(state: Arc<AppState>, allow_ingest: bool) -> Router {
    let mut router = Router::new()
        .route("/", get(dashboard))
        .route("/api/v1/health", get(health))
        .route("/api/v1/sessions", get(list_sessions))
        .route("/api/v1/sessions/{id}", get(get_session))
        .route("/api/v1/events", get(sse_events));
    if allow_ingest {
        router = router.route("/api/v1/hooks/ingest", post(ingest_hook));
    }
    router.with_state(state)
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn preview_collapses_whitespace_and_truncates_on_char_boundaries() {
        assert_eq!(preview("  hello\n  world  ", 50), "hello world");
        assert_eq!(preview("abcdef", 3), "abc…");
        assert_eq!(preview("ăâîșț", 2), "ăâ…");
    }

    #[test]
    fn project_name_uses_last_path_component() {
        assert_eq!(project_name(r"C:\\work\\demo-project"), "demo-project");
        assert_eq!(project_name("/home/user/demo-project/"), "demo-project");
        assert_eq!(project_name(""), "unknown-project");
    }

    #[test]
    fn tool_summary_picks_relevant_input_field() {
        assert_eq!(
            tool_summary("Bash", &json!({"command": "echo ok"})),
            "Bash: echo ok"
        );
        assert_eq!(
            tool_summary("Edit", &json!({"file_path": "src/main.rs"})),
            "Edit: src/main.rs"
        );
        assert_eq!(
            tool_summary("Grep", &json!({"pattern": "fn main"})),
            "Grep: fn main"
        );
        assert_eq!(tool_summary("Custom", &json!({})), "Custom");
    }
}
