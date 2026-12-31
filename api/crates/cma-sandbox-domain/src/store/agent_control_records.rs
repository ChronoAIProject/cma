use serde::{Deserialize, Serialize};

use crate::lease::MajorOpKind;
use crate::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_control_records_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentStopReason {
    Owner,
    Operator,
    RuntimeLost,
    SandboxRetired,
    BindingRetired,
    Failed,
}

impl AgentStopReason {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_reason_rule(*self, result)))]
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

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AgentControlStoreError {
    #[cfg_attr(not(verus_keep_ghost), error("agent not found"))]
    NotFound,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent status does not permit the requested control operation: {status:?}")
    )]
    StatusConflict { status: AgentStatus },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent work conflicts with the requested control operation: {op_kind:?}")
    )]
    WorkConflict { op_kind: MajorOpKind },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent stop reason conflicts with the durable request")
    )]
    StopReasonConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent changed while the control operation was requested")
    )]
    Conflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("an exact native Agent Close observation is required")
    )]
    RestartEvidenceRequired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the stopped Agent's retained turn could not be settled")
    )]
    RestartTurnUnsettled,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent worktree recovery is not eligible")
    )]
    WorktreeRecoveryConflict,
    #[cfg_attr(not(verus_keep_ghost), error("agent limit reached: {live} of {limit}"))]
    LimitReached { limit: u8, live: u8 },
    #[cfg_attr(not(verus_keep_ghost), error("stored agent data is not usable: {0}"))]
    Corrupt(String),
    #[cfg_attr(not(verus_keep_ghost), error("agent control store unavailable: {0}"))]
    Unavailable(String),
}
