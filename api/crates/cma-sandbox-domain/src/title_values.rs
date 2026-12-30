//! Shared retained values for durable Agent titles.

/// Content-free failures from the durable title boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AgentTitleStoreError {
    #[error("agent title record not found")]
    NotFound,
    #[error("agent title record already exists")]
    Duplicate,
    #[error("invalid agent title claim")]
    InvalidClaim,
    #[error("invalid agent title timestamp")]
    InvalidTimestamp,
    #[error("agent log sequence would not be gap-free")]
    SequenceConflict,
    #[error("agent log capacity exceeded")]
    AgentLogCapacityExceeded,
    #[error("invalid agent title page")]
    InvalidPage,
    #[error("agent title store unavailable")]
    Unavailable,
    #[error("stored agent title data is not usable")]
    Corrupt,
}
