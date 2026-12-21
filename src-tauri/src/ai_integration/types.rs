//! O contrato com o front (brief da Fase 1b, seção 4). Campos em snake_case.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiState {
    Working,
    WaitingYou,
    Done,
    Error,
    Stopped,
    NoSignal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    Online,
    Offline,
    PortInUse,
    Unauthorized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingKind {
    Permission,
    Question,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AiSession {
    pub session_id: String,
    pub name: String,
    pub cwd: String,
    pub state: AiState,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub ai_elapsed_ms: u64,
    pub last_tool: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AiPending {
    pub request_id: String,
    pub session_id: String,
    pub name: String,
    pub kind: PendingKind,
    pub tool_name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AiOverview {
    /// Pelo menos um destino conectado.
    pub enabled: bool,
    pub service: ServiceStatus,
    pub most_urgent: Option<AiState>,
    /// Sem as sessões "stopped".
    pub sessions: Vec<AiSession>,
    /// O mais antigo primeiro.
    pub pending: Vec<AiPending>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    ClaudeUser,
    Folder { path: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetStatus {
    Connected,
    Disconnected,
    NeedsRepair,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IntegrationTarget {
    pub target: Target,
    pub label: Option<String>,
    pub status: TargetStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IntegrationStatus {
    pub targets: Vec<IntegrationTarget>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConnectPreview {
    pub file: String,
    pub creates_file: bool,
    pub events: Vec<String>,
    pub backup_file: Option<String>,
    pub warnings: Vec<String>,
}
