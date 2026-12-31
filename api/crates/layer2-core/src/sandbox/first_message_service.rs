//! Shared first-message worker authority and dispatch outcomes.

use super::{AgentOperationError, FirstMessageRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentWorkAuthority {
    pub holder: String,
    pub fence: u64,
}

impl AgentWorkAuthority {
    pub fn new(holder: String, fence: u64) -> Result<Self, AgentOperationError> {
        if holder.trim().is_empty() || fence == 0 {
            return Err(AgentOperationError::InvalidRequest(
                "agent work authority is invalid".into(),
            ));
        }
        Ok(Self { holder, fence })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstMessageDispatchOutcome {
    NotConfigured,
    CommonCommand(FirstMessageRecord),
    Accepted(FirstMessageRecord),
    Retryable(FirstMessageRecord),
    InProgress(FirstMessageRecord),
    RecoveryRequired(FirstMessageRecord),
}
