//! Serializable domain models for the backend API and events.

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
pub struct PendingInteraction {
    pub id: String,
    pub kind: String,
    pub tool_name: String,
    pub summary: String,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub project: String,
    pub cwd: String,
    pub state: SessionState,
    pub created_at: u64,
    pub last_activity: u64,
    pub last_prompt: String,
    pub last_assistant: String,
    pub current_tool: Option<String>,
    pub pending_interaction: Option<PendingInteraction>,
    #[serde(skip_serializing)]
    pub transcript_path: String,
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InteractionStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct Interaction {
    pub id: String,
    pub session_id: String,
    pub project: String,
    pub session_title: String,
    pub kind: String,
    pub tool_name: String,
    pub tool_input: Value,
    pub permission_suggestions: Option<Value>,
    pub summary: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub status: InteractionStatus,
    pub resolved_at: Option<u64>,
    pub resolved_by: Option<String>,
    pub resolved_by_name: Option<String>,
    pub decision_message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicDevice {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub last_seen_at: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PromptStatus {
    Queued,
    Sending,
    Submitted,
    Confirmed,
    Failed,
    DeliveryUncertain,
}

#[derive(Debug, Clone, Serialize)]
pub struct PromptRecord {
    pub id: String,
    pub session_id: String,
    pub client_request_id: Option<String>,
    pub prompt: String,
    pub status: PromptStatus,
    pub created_at: u64,
    pub updated_at: u64,
    pub submitted_at: Option<u64>,
    pub confirmed_at: Option<u64>,
    pub claude_prompt_id: Option<String>,
    pub error: Option<String>,
    pub detail: Option<String>,
}
