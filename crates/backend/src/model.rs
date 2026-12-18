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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    #[serde(default)]
    pub archived: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub id: String,
    pub session_id: String,
    pub filename: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaRef {
    pub id: String,
    pub media_type: Option<String>,
    pub name: Option<String>,
    pub byte_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversationPage {
    pub session_id: String,
    pub available: bool,
    pub items: Vec<ConversationItem>,
    pub has_more: bool,
    pub before_cursor: Option<String>,
    pub after_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConversationItem {
    UserMessage {
        id: String,
        ts_ms: u64,
        blocks: Vec<ConversationBlock>,
    },
    AssistantMessage {
        id: String,
        message_id: String,
        ts_ms: u64,
        blocks: Vec<ConversationBlock>,
    },
    ToolResult {
        id: String,
        tool_use_id: String,
        ts_ms: u64,
        content: String,
        is_error: bool,
        truncated: bool,
        image_count: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        media: Vec<MediaRef>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConversationBlock {
    Text {
        text: String,
        truncated: bool,
    },
    Thinking {
        text: String,
        truncated: bool,
    },
    Image {
        media_type: Option<String>,
        media_id: Option<String>,
        byte_size: Option<u64>,
    },
    Document {
        media_id: Option<String>,
        name: String,
        media_type: Option<String>,
        byte_size: Option<u64>,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentInfo>,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "STARTING",
            Self::Idle => "IDLE",
            Self::Running => "RUNNING",
            Self::WaitingForPermission => "WAITING_FOR_PERMISSION",
            Self::WaitingForUserInput => "WAITING_FOR_USER_INPUT",
            Self::WaitingForPlanApproval => "WAITING_FOR_PLAN_APPROVAL",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Interrupted => "INTERRUPTED",
            Self::Disconnected => "DISCONNECTED",
            Self::Closed => "CLOSED",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "STARTING" => Self::Starting,
            "IDLE" => Self::Idle,
            "RUNNING" => Self::Running,
            "WAITING_FOR_PERMISSION" => Self::WaitingForPermission,
            "WAITING_FOR_USER_INPUT" => Self::WaitingForUserInput,
            "WAITING_FOR_PLAN_APPROVAL" => Self::WaitingForPlanApproval,
            "COMPLETED" => Self::Completed,
            "FAILED" => Self::Failed,
            "INTERRUPTED" => Self::Interrupted,
            "DISCONNECTED" => Self::Disconnected,
            "CLOSED" => Self::Closed,
            _ => Self::Unknown,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Closed)
    }

    /// Explicit state-machine transitions for the FR-02 session vocabulary.
    /// Returns false when a transition is not part of the documented graph.
    pub fn can_transition_to(self, next: Self) -> bool {
        use SessionState::*;
        if self == next {
            return true;
        }
        match self {
            Starting => matches!(
                next,
                Idle | Running
                    | WaitingForPermission
                    | Completed
                    | Failed
                    | Interrupted
                    | Disconnected
                    | Closed
                    | Unknown
            ),
            Idle => matches!(
                next,
                Running
                    | WaitingForPermission
                    | WaitingForUserInput
                    | WaitingForPlanApproval
                    | Completed
                    | Failed
                    | Disconnected
                    | Closed
                    | Unknown
                    | Starting
            ),
            Running => matches!(
                next,
                Idle | WaitingForPermission
                    | WaitingForUserInput
                    | WaitingForPlanApproval
                    | Completed
                    | Failed
                    | Interrupted
                    | Disconnected
                    | Closed
                    | Unknown
            ),
            WaitingForPermission | WaitingForUserInput | WaitingForPlanApproval => matches!(
                next,
                Idle | Running | Completed | Failed | Interrupted | Disconnected | Closed | Unknown
            ),
            Completed => matches!(
                next,
                Idle | Running | Failed | Disconnected | Closed | Unknown | Starting
            ),
            Failed => matches!(
                next,
                Idle | Running | Completed | Disconnected | Closed | Unknown | Starting
            ),
            Interrupted => matches!(
                next,
                Idle | Running | Completed | Failed | Disconnected | Closed | Unknown | Starting
            ),
            Disconnected => matches!(
                next,
                Idle | Running | Completed | Failed | Closed | Unknown | Starting
            ),
            Closed => matches!(next, Idle | Running | Failed | Starting | Unknown),
            Unknown => true,
        }
    }
}

impl InteractionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Expired => "EXPIRED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "PENDING" => Self::Pending,
            "APPROVED" => Self::Approved,
            "REJECTED" => Self::Rejected,
            "EXPIRED" => Self::Expired,
            "CANCELLED" => Self::Cancelled,
            _ => Self::Expired,
        }
    }
}

impl PromptStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Sending => "SENDING",
            Self::Submitted => "SUBMITTED",
            Self::Confirmed => "CONFIRMED",
            Self::Failed => "FAILED",
            Self::DeliveryUncertain => "DELIVERY_UNCERTAIN",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "QUEUED" => Self::Queued,
            "SENDING" => Self::Sending,
            "SUBMITTED" => Self::Submitted,
            "CONFIRMED" => Self::Confirmed,
            "FAILED" => Self::Failed,
            _ => Self::DeliveryUncertain,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Confirmed | Self::Failed | Self::DeliveryUncertain
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    pub id: i64,
    pub ts_ms: u64,
    pub action: String,
    pub actor_device_id: Option<String>,
    pub actor_device_name: Option<String>,
    pub session_id: Option<String>,
    pub interaction_id: Option<String>,
    pub prompt_id: Option<String>,
    pub detail: Option<Value>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotificationPriority {
    Min,
    Low,
    Default,
    High,
    Urgent,
}

impl NotificationPriority {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Min => 1,
            Self::Low => 2,
            Self::Default => 3,
            Self::High => 4,
            Self::Urgent => 5,
        }
    }

    pub fn parse_u8(value: u8) -> Self {
        match value {
            1 => Self::Min,
            2 => Self::Low,
            4 => Self::High,
            5 => Self::Urgent,
            _ => Self::Default,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub privacy_safe_content: bool,
    pub include_project_name: bool,
    pub quiet_hours_enabled: bool,
    pub quiet_hours_start_minutes: u32,
    pub quiet_hours_end_minutes: u32,
    pub quiet_hours_bypass_urgent: bool,
    pub permission_reminder_ms: u64,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            privacy_safe_content: true,
            include_project_name: false,
            quiet_hours_enabled: false,
            quiet_hours_start_minutes: 22 * 60,
            quiet_hours_end_minutes: 7 * 60,
            quiet_hours_bypass_urgent: true,
            permission_reminder_ms: 60_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionNotificationPrefs {
    pub session_id: String,
    pub muted: bool,
    pub reminders_enabled: bool,
}

impl SessionNotificationPrefs {
    pub fn defaults(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            muted: false,
            reminders_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotificationDeliveryStatus {
    Pending,
    Sent,
    Failed,
    Suppressed,
}

impl NotificationDeliveryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Sent => "SENT",
            Self::Failed => "FAILED",
            Self::Suppressed => "SUPPRESSED",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "PENDING" => Self::Pending,
            "SENT" => Self::Sent,
            "FAILED" => Self::Failed,
            _ => Self::Suppressed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub id: i64,
    pub dedupe_key: String,
    pub session_id: Option<String>,
    pub interaction_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub priority: NotificationPriority,
    pub tags: Vec<String>,
    pub click_url: Option<String>,
    pub actions: Vec<Value>,
    pub status: NotificationDeliveryStatus,
    pub attempts: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub sent_at: Option<u64>,
    pub error: Option<String>,
    pub reason: Option<String>,
}
