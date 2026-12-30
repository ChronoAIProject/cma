#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::lifecycle_blocker::SandboxLifecycleBlocker;
use crate::quota_usage::SandboxQuotaUsage;
use crate::status::SandboxStatus;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum SandboxStoreError {
    #[cfg_attr(not(verus_keep_ghost), error("account deletion is in progress"))]
    AccountDeletionInProgress,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Budget(crate::budget_error::BudgetError),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new work is temporarily paused; existing work continues")
    )]
    AdmissionPaused,
    #[cfg_attr(not(verus_keep_ghost), error("active session capacity is unavailable"))]
    SessionCapacityUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("transaction cleanup capacity is exhausted")
    )]
    TransactionCleanupCapacityExhausted,
    #[cfg_attr(not(verus_keep_ghost), error("record not found"))]
    NotFound,
    #[cfg_attr(not(verus_keep_ghost), error("record already exists"))]
    Duplicate,
    #[cfg_attr(not(verus_keep_ghost), error("record revision changed"))]
    Conflict,
    /// The running turn was begun under an authority that has since ended.
    /// Unlike a conflict, trying again cannot succeed.
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the authority this turn began under has ended")
    )]
    AuthorityEnded,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("sandbox checkpoint is in progress; input was not admitted")
    )]
    CheckpointInProgress,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("sandbox lifecycle is busy: {status:?} ({reason:?})")
    )]
    LifecycleBusy {
        status: SandboxStatus,
        reason: SandboxLifecycleBlocker,
    },
    #[cfg_attr(not(verus_keep_ghost), error("event sequence would not be gap-free"))]
    SequenceConflict,
    #[cfg_attr(not(verus_keep_ghost), error("Agent output capture advanced"))]
    CaptureAdvanced,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("captured output does not match the command dispatch")
    )]
    CommandOutputMismatch,
    #[cfg_attr(not(verus_keep_ghost), error("agent log capacity exceeded"))]
    AgentLogCapacityExceeded,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("sandbox limit reached: {live} of {limit}")
    )]
    LimitReached {
        limit: u16,
        live: u16,
        usage: SandboxQuotaUsage,
    },
    #[cfg_attr(not(verus_keep_ghost), error("global sandbox capacity is unavailable"))]
    GlobalCapacityReached,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("sandbox is not ready for workspace admission")
    )]
    SandboxNotReady,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the original runtime image could not be verified")
    )]
    RetainedRuntimeUnverified,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Resume the Sandbox, then retry Delete workspace.")
    )]
    WorkspaceRemovalSandboxPaused,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("workspace name is already live in the sandbox")
    )]
    WorkspaceNameConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("workspace limit reached: {live} of {limit}")
    )]
    WorkspaceLimitReached { limit: u8, live: u8 },
    #[cfg_attr(not(verus_keep_ghost), error("workspace still has live agents"))]
    WorkspaceHasLiveAgents,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("workspace provisioning origin is already occupied")
    )]
    WorkspaceOriginConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("workspace preparation recovery is not eligible")
    )]
    WorkspaceRecoveryConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("sandbox trigger origin is already bound to another request")
    )]
    SandboxOriginConflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("workspace is not ready for agent admission")
    )]
    WorkspaceNotReady,
    #[cfg_attr(not(verus_keep_ghost), error("agent limit reached: {live} of {limit}"))]
    AgentLimitReached { limit: u8, live: u8 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("lifecycle first message requires trusted owner attribution")
    )]
    FirstMessageAttributionInvalid,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent creation key is already bound to another request")
    )]
    AgentCreationConflict,
    #[cfg_attr(not(verus_keep_ghost), error("invalid page request"))]
    InvalidPage,
    #[cfg_attr(not(verus_keep_ghost), error("transaction invariant failed: {0}"))]
    InvalidTransaction(&'static str),
    #[cfg_attr(not(verus_keep_ghost), error("sandbox store unavailable: {0}"))]
    Unavailable(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("agent message update was not published: {0}")
    )]
    AgentMessageUpdateUnpublished(String),
    #[cfg_attr(not(verus_keep_ghost), error("stored sandbox data is not usable: {0}"))]
    Corrupt(String),
}
