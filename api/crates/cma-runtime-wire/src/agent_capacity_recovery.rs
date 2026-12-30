use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapacityRecoveryError {
    #[error("restricted native recovery is unsupported")]
    Unsupported,
    #[error("restricted native recovery is unavailable")]
    Unavailable,
    #[error("restricted recovery identity is invalid or changed")]
    IdentityConflict,
    #[error("native state requires input/output reconciliation")]
    StateUnconfirmed,
    #[error("retained output boundary is incomplete")]
    OutputUnconfirmed,
}

pub type CapacityRecoveryResult<T> = Result<T, CapacityRecoveryError>;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConfirmedAgentState {
    Idle,
    Working {
        prompt_id: String,
    },
    WaitingApproval {
        prompt_id: String,
        approval_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedOutputBoundary {
    pub stream_id: String,
    pub acknowledged_through: u64,
    pub first_retained: u64,
    pub observed_through: u64,
}
