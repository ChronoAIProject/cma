use crate::sandbox::{SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxStoreError {
    #[error("sandbox_receiver_contract_mismatch")]
    SandboxReceiverContractMismatch,
    #[error("account deletion is in progress")]
    AccountDeletionInProgress,
    #[error(transparent)]
    Budget(crate::budget::BudgetError),
    #[error("new work is temporarily paused; existing work continues")]
    AdmissionPaused,
    #[error("active session capacity is unavailable")]
    SessionCapacityUnavailable,
    #[error("transaction cleanup capacity is exhausted")]
    TransactionCleanupCapacityExhausted,
    #[error("record not found")]
    NotFound,
    #[error("record already exists")]
    Duplicate,
    #[error("record revision changed")]
    Conflict,
    #[error("sandbox checkpoint is in progress; input was not admitted")]
    CheckpointInProgress,
    #[error("sandbox lifecycle is busy: {status:?} ({reason:?})")]
    LifecycleBusy {
        status: SandboxStatus,
        reason: SandboxLifecycleBlocker,
    },
    #[error("event sequence would not be gap-free")]
    SequenceConflict,
    #[error("Agent output capture advanced")]
    CaptureAdvanced,
    #[error("captured output does not match the command dispatch")]
    CommandOutputMismatch,
    #[error("agent log capacity exceeded")]
    AgentLogCapacityExceeded,
    #[error("sandbox limit reached: {live} of {limit}")]
    LimitReached {
        limit: u16,
        live: u16,
        usage: SandboxQuotaUsage,
    },
    #[error("global sandbox capacity is unavailable")]
    GlobalCapacityReached,
    #[error("sandbox is not ready for workspace admission")]
    SandboxNotReady,
    #[error("the original runtime image could not be verified")]
    RetainedRuntimeUnverified,
    #[error("Resume the Sandbox, then retry Delete workspace.")]
    WorkspaceRemovalSandboxPaused,
    #[error("workspace name is already live in the sandbox")]
    WorkspaceNameConflict,
    #[error("workspace limit reached: {live} of {limit}")]
    WorkspaceLimitReached { limit: u8, live: u8 },
    #[error("workspace still has live agents")]
    WorkspaceHasLiveAgents,
    #[error("workspace provisioning origin is already occupied")]
    WorkspaceOriginConflict,
    #[error("workspace preparation recovery is not eligible")]
    WorkspaceRecoveryConflict,
    #[error("sandbox trigger origin is already bound to another request")]
    SandboxOriginConflict,
    #[error("workspace is not ready for agent admission")]
    WorkspaceNotReady,
    #[error("agent limit reached: {live} of {limit}")]
    AgentLimitReached { limit: u8, live: u8 },
    #[error("lifecycle first message requires trusted owner attribution")]
    FirstMessageAttributionInvalid,
    #[error("agent creation key is already bound to another request")]
    AgentCreationConflict,
    #[error("invalid page request")]
    InvalidPage,
    #[error("transaction invariant failed: {0}")]
    InvalidTransaction(&'static str),
    #[error("sandbox store unavailable: {0}")]
    Unavailable(String),
    #[error("agent message update was not published: {0}")]
    AgentMessageUpdateUnpublished(String),
    #[error("stored sandbox data is not usable: {0}")]
    Corrupt(String),
}
