//! Persisted workflow stages and the public status of an Agent access request.

#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("requests_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentAccessPhase {
    Pending,
    Connecting,
    WaitingQuiet,
    Updating,
    Pausing,
    Granting,
    Reviving,
    Notifying,
    Succeeded,
    Denied,
    Failed,
}
impl AgentAccessPhase {
    #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures phase_terminal(self, out)))]
    pub fn terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Denied | Self::Failed)
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures phase_applying(self, out)))]
    pub fn applying(self) -> bool {
        matches!(
            self,
            Self::WaitingQuiet
                | Self::Updating
                | Self::Pausing
                | Self::Granting
                | Self::Reviving
                | Self::Notifying
        )
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(out => ensures phase_status(self, out)))]
    pub fn status(self) -> AgentAccessStatus {
        match self {
            Self::Pending => AgentAccessStatus::Pending,
            Self::Connecting => AgentAccessStatus::Connecting,
            Self::Succeeded => AgentAccessStatus::Succeeded,
            Self::Denied => AgentAccessStatus::Denied,
            Self::Failed => AgentAccessStatus::Failed,
            _ => AgentAccessStatus::Applying,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentAccessStatus {
    Pending,
    Connecting,
    Applying,
    Succeeded,
    Denied,
    Failed,
}
