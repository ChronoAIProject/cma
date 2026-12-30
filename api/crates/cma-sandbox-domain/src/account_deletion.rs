//! Typed account deletion refusals.

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountDeletionError {
    #[error("account deletion is unavailable")]
    Unavailable,
    #[error("irreversible deletion must be acknowledged")]
    AcknowledgementRequired,
    #[error("account deletion requires an owner session")]
    RequiresOwnerSession,
    #[error("account deletion was not found")]
    NotFound,
    #[error("account deletion changed")]
    Conflict,
    #[error("invalid account deletion transition")]
    Invalid,
    #[error("invalid idempotency key")]
    InvalidIdempotencyKey,
    #[error("account deletion lease is stale")]
    StaleFence,
    #[error("replay the same request to reconcile its commit")]
    RecoveryRequired,
    #[error("account deletion is in progress")]
    InProgress,
    #[error("account deletion store unavailable: {0}")]
    Store(String),
}
