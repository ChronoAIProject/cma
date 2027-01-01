use crate::sandbox::{SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxStoreError {
    #[error("account deletion is in progress")]
    AccountDeletionInProgress,
    #[error("the Sandbox owner's billing account has insufficient credits")]
    CreditRestricted,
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
    /// The running turn was begun under an authority that has since ended.
    /// Unlike a conflict, trying again cannot succeed.
    #[error("the authority this turn began under has ended")]
    AuthorityEnded,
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

impl cma_operation_runner::agent_ownership::member_admission::MemberWriteError
    for SandboxStoreError
{
    fn conflict() -> Self {
        Self::Conflict
    }

    fn unavailable(reason: String) -> Self {
        Self::Unavailable(reason)
    }
}

impl cma_operation_runner::fenced_timeout::TimeoutError for SandboxStoreError {
    fn retained_runtime_unverified() -> Self {
        Self::RetainedRuntimeUnverified
    }
}
