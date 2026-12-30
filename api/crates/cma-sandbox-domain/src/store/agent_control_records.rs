use serde::{Deserialize, Serialize};

use crate::lease::MajorOpKind;
use crate::status::AgentStatus;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStopReason {
    Owner,
    Operator,
    RuntimeLost,
    SandboxRetired,
    BindingRetired,
    Failed,
}

impl AgentStopReason {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Operator => "operator",
            Self::RuntimeLost => "runtime_lost",
            Self::SandboxRetired => "sandbox_retired",
            Self::BindingRetired => "binding_retired",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentControlStoreError {
    #[error("agent not found")]
    NotFound,
    #[error("agent status does not permit the requested control operation: {status:?}")]
    StatusConflict { status: AgentStatus },
    #[error("agent work conflicts with the requested control operation: {op_kind:?}")]
    WorkConflict { op_kind: MajorOpKind },
    #[error("agent stop reason conflicts with the durable request")]
    StopReasonConflict,
    #[error("agent changed while the control operation was requested")]
    Conflict,
    #[error("an exact native Agent Close observation is required")]
    RestartEvidenceRequired,
    #[error("the stopped Agent's retained turn could not be settled")]
    RestartTurnUnsettled,
    #[error("agent worktree recovery is not eligible")]
    WorktreeRecoveryConflict,
    #[error("agent limit reached: {live} of {limit}")]
    LimitReached { limit: u8, live: u8 },
    #[error("stored agent data is not usable: {0}")]
    Corrupt(String),
    #[error("agent control store unavailable: {0}")]
    Unavailable(String),
}
