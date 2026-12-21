use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AiState {
    Working,
    WaitingYou,
    Done,
    Error,
    Stopped,
    NoSignal,
}

impl AiState {
    pub fn as_str(&self) -> &str {
        match self {
            AiState::Working => "working",
            AiState::WaitingYou => "waiting_you",
            AiState::Done => "done",
            AiState::Error => "error",
            AiState::Stopped => "stopped",
            AiState::NoSignal => "no_signal",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "working" => Some(AiState::Working),
            "waiting_you" => Some(AiState::WaitingYou),
            "done" => Some(AiState::Done),
            "error" => Some(AiState::Error),
            "stopped" => Some(AiState::Stopped),
            "no_signal" => Some(AiState::NoSignal),
            _ => None,
        }
    }
}

impl FromStr for AiState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| format!("Unknown AiState: {}", s))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum HookEventName {
    UserPromptSubmit,
    PostToolUse,
    PostToolUseFailure,
    PermissionRequest,
    Stop,
    StopFailure,
    SessionEnd,
    Notification,
    PostToolBatch,
    Interrupt,
}

impl HookEventName {
    pub fn as_str(&self) -> &str {
        match self {
            HookEventName::UserPromptSubmit => "UserPromptSubmit",
            HookEventName::PostToolUse => "PostToolUse",
            HookEventName::PostToolUseFailure => "PostToolUseFailure",
            HookEventName::PermissionRequest => "PermissionRequest",
            HookEventName::Stop => "Stop",
            HookEventName::StopFailure => "StopFailure",
            HookEventName::SessionEnd => "SessionEnd",
            HookEventName::Notification => "Notification",
            HookEventName::PostToolBatch => "PostToolBatch",
            HookEventName::Interrupt => "Interrupt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "UserPromptSubmit" => Some(HookEventName::UserPromptSubmit),
            "PostToolUse" => Some(HookEventName::PostToolUse),
            "PostToolUseFailure" => Some(HookEventName::PostToolUseFailure),
            "PermissionRequest" => Some(HookEventName::PermissionRequest),
            "Stop" => Some(HookEventName::Stop),
            "StopFailure" => Some(HookEventName::StopFailure),
            "SessionEnd" => Some(HookEventName::SessionEnd),
            "Notification" => Some(HookEventName::Notification),
            "PostToolBatch" => Some(HookEventName::PostToolBatch),
            "Interrupt" => Some(HookEventName::Interrupt),
            _ => None,
        }
    }
}

impl FromStr for HookEventName {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| format!("Unknown HookEventName: {}", s))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSession {
    pub session_id: String,
    pub cwd: String,
    pub state: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub last_event_at: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiWorkSpan {
    pub span_id: String,
    pub session_id: String,
    pub start_at: String,
    pub end_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiRequest {
    pub request_id: String,
    pub session_id: String,
    pub tool_name: String,
    pub created_at: String,
    pub cleaned_at: Option<String>,
    /// When the request became visible to the person. None: Claude may have approved it alone.
    pub confirmed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiEvent {
    pub event_id: String,
    pub session_id: String,
    pub hook_event_name: String,
    pub tool_name: Option<String>,
    pub error_type: Option<String>,
    pub created_at: String,
}

// Entrada do hook - tolerant deserialization
// Extra fields are ignored by serde(deny_unknown_fields is NOT set)
#[derive(Debug, Deserialize)]
pub struct HookPayload {
    pub hook_event_name: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub tool_input: Option<serde_json::Value>,
    /// Only in Notification (ex.: "permission_prompt")
    #[serde(default)]
    pub notification_type: Option<String>,
    /// Only in PostToolBatch
    #[serde(default, deserialize_with = "readable_calls")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// Only in the events of a subagent
    #[serde(default, deserialize_with = "agent_name")]
    pub agent_id: Option<String>,
    /// Only in Stop and SubagentStop: ids of the background tasks still alive. Nothing else
    /// of each task is read.
    #[serde(default, deserialize_with = "task_ids")]
    pub background_tasks: Option<Vec<String>>,
}

/// Text is expected. Any other value still marks a subagent, so it is kept as written
fn agent_name<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Null => None,
        serde_json::Value::String(name) => Some(name),
        other => Some(other.to_string()),
    })
}

/// An unexpected shape counts as no list: it must not drop the event. That includes a list
/// with an item without a text id, which could be the subagent that is waiting
fn task_ids<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_array().and_then(|tasks| {
        tasks.iter().map(|task| task.get("id")?.as_str().map(String::from)).collect()
    }))
}

/// Neither one unreadable item nor another shape of list must drop the event
fn readable_calls<'de, D>(deserializer: D) -> Result<Option<Vec<ToolCall>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let serde_json::Value::Array(items) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    Ok(Some(items.into_iter().filter_map(|item| serde_json::from_value(item).ok()).collect()))
}

#[derive(Debug, Deserialize)]
pub struct ToolCall {
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: Option<serde_json::Value>,
}

// Saída de /api/ai/state
#[derive(Debug, Serialize)]
pub struct AiStateResponse {
    pub sessions: Vec<SessionSnapshot>,
    pub timestamp: String,
}

#[derive(Debug, Serialize)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub cwd: String,
    pub state: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub ai_elapsed_ms: u64,
    pub pending_requests: Vec<RequestSnapshot>,
    pub last_tool: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RequestSnapshot {
    pub request_id: String,
    pub tool_name: String,
    pub created_at: String,
    pub pending_ms: u64,
    /// The person is being asked something, not only for permission
    pub question: bool,
}

// Saída de /api/ai/report
#[derive(Debug, Serialize)]
pub struct AiReportResponse {
    pub period: PeriodInfo,
    pub summary: SummaryInfo,
    pub by_project: Vec<ProjectReport>,
    pub by_tool: Vec<ToolReport>,
    pub sessions: Vec<SessionReport>,
}

#[derive(Debug, Serialize)]
pub struct PeriodInfo {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Serialize)]
pub struct SummaryInfo {
    pub ai_time_ms: u64,
    pub sessions_count: u32,
    pub errors_count: u32,
}

#[derive(Debug, Serialize)]
pub struct ProjectReport {
    pub cwd: String,
    pub ai_time_ms: u64,
    pub sessions: u32,
    pub errors: u32,
}

#[derive(Debug, Serialize)]
pub struct ToolReport {
    pub tool_name: String,
    pub calls: u32,
    pub ai_time_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct SessionReport {
    pub session_id: String,
    pub cwd: String,
    pub started_at: String,
    pub ended_at: String,
    pub ai_elapsed_ms: u64,
    pub ai_waiting_ms: u64,
    pub state: String,
}
