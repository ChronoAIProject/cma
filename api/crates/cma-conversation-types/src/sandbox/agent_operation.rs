#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_operation_spec.rs");

#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentApprovalDecision {
    Allow,
    Deny,
    Abort,
}

impl AgentApprovalDecision {
    // Rule — Return the exact lowercase spelling of each approval decision.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures approval_label(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Abort => "abort",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentOperationKind {
    SendMessage,
    Steer,
    Interrupt,
    AnswerApproval,
    UpdateSettings,
    RefreshContext,
}
