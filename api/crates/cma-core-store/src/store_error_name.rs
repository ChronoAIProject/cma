//! The exact name of every Store error. Rules group the names, this file never does.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_log_segments::TransactionLogError;
use layer2_core::sandbox::store::SandboxStoreError;

/// One name for each error of the Store, without its text or numbers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoreErrorName {
    AccountDeletionInProgress,
    CreditRestricted,
    Budget,
    AdmissionPaused,
    SessionCapacityUnavailable,
    TransactionCleanupCapacityExhausted,
    NotFound,
    Duplicate,
    Conflict,
    AuthorityEnded,
    CheckpointInProgress,
    LifecycleBusy,
    SequenceConflict,
    CaptureAdvanced,
    CommandOutputMismatch,
    AgentLogCapacityExceeded,
    LimitReached,
    GlobalCapacityReached,
    SandboxNotReady,
    RetainedRuntimeUnverified,
    WorkspaceRemovalSandboxPaused,
    WorkspaceNameConflict,
    WorkspaceLimitReached,
    WorkspaceHasLiveAgents,
    WorkspaceOriginConflict,
    WorkspaceRecoveryConflict,
    SandboxOriginConflict,
    WorkspaceNotReady,
    AgentLimitReached,
    FirstMessageAttributionInvalid,
    AgentCreationConflict,
    InvalidPage,
    InvalidTransaction,
    Unavailable,
    AgentMessageUpdateUnpublished,
    Corrupt,
}

// formal: no decision — Name each Store error by its own name. No two errors share one. | Layer 2 store error | agent_log_rows::each_store_error_has_its_own_name_and_interrupt_outcome compares all names.
pub fn store_error_name(error: &SandboxStoreError) -> StoreErrorName {
    match error {
        SandboxStoreError::AccountDeletionInProgress => StoreErrorName::AccountDeletionInProgress,
        SandboxStoreError::CreditRestricted => StoreErrorName::CreditRestricted,
        SandboxStoreError::Budget(_) => StoreErrorName::Budget,
        SandboxStoreError::AdmissionPaused => StoreErrorName::AdmissionPaused,
        SandboxStoreError::SessionCapacityUnavailable => StoreErrorName::SessionCapacityUnavailable,
        SandboxStoreError::TransactionCleanupCapacityExhausted => {
            StoreErrorName::TransactionCleanupCapacityExhausted
        }
        SandboxStoreError::NotFound => StoreErrorName::NotFound,
        SandboxStoreError::Duplicate => StoreErrorName::Duplicate,
        SandboxStoreError::Conflict => StoreErrorName::Conflict,
        SandboxStoreError::AuthorityEnded => StoreErrorName::AuthorityEnded,
        SandboxStoreError::CheckpointInProgress => StoreErrorName::CheckpointInProgress,
        SandboxStoreError::LifecycleBusy { .. } => StoreErrorName::LifecycleBusy,
        SandboxStoreError::SequenceConflict => StoreErrorName::SequenceConflict,
        SandboxStoreError::CaptureAdvanced => StoreErrorName::CaptureAdvanced,
        SandboxStoreError::CommandOutputMismatch => StoreErrorName::CommandOutputMismatch,
        SandboxStoreError::AgentLogCapacityExceeded => StoreErrorName::AgentLogCapacityExceeded,
        SandboxStoreError::LimitReached { .. } => StoreErrorName::LimitReached,
        SandboxStoreError::GlobalCapacityReached => StoreErrorName::GlobalCapacityReached,
        SandboxStoreError::SandboxNotReady => StoreErrorName::SandboxNotReady,
        SandboxStoreError::RetainedRuntimeUnverified => StoreErrorName::RetainedRuntimeUnverified,
        SandboxStoreError::WorkspaceRemovalSandboxPaused => {
            StoreErrorName::WorkspaceRemovalSandboxPaused
        }
        SandboxStoreError::WorkspaceNameConflict => StoreErrorName::WorkspaceNameConflict,
        SandboxStoreError::WorkspaceLimitReached { .. } => StoreErrorName::WorkspaceLimitReached,
        SandboxStoreError::WorkspaceHasLiveAgents => StoreErrorName::WorkspaceHasLiveAgents,
        SandboxStoreError::WorkspaceOriginConflict => StoreErrorName::WorkspaceOriginConflict,
        SandboxStoreError::WorkspaceRecoveryConflict => StoreErrorName::WorkspaceRecoveryConflict,
        SandboxStoreError::SandboxOriginConflict => StoreErrorName::SandboxOriginConflict,
        SandboxStoreError::WorkspaceNotReady => StoreErrorName::WorkspaceNotReady,
        SandboxStoreError::AgentLimitReached { .. } => StoreErrorName::AgentLimitReached,
        SandboxStoreError::FirstMessageAttributionInvalid => {
            StoreErrorName::FirstMessageAttributionInvalid
        }
        SandboxStoreError::AgentCreationConflict => StoreErrorName::AgentCreationConflict,
        SandboxStoreError::InvalidPage => StoreErrorName::InvalidPage,
        SandboxStoreError::InvalidTransaction(_) => StoreErrorName::InvalidTransaction,
        SandboxStoreError::Unavailable(_) => StoreErrorName::Unavailable,
        SandboxStoreError::AgentMessageUpdateUnpublished(_) => {
            StoreErrorName::AgentMessageUpdateUnpublished
        }
        SandboxStoreError::Corrupt(_) => StoreErrorName::Corrupt,
    }
}

/// The name of a domain error. A driver error has none.
// formal: no decision — Name the domain error and keep a driver error apart. | Layer 2 store error | agent_log_rows::each_store_error_has_its_own_name_and_interrupt_outcome compares all names.
pub fn log_error_name(error: &TransactionLogError) -> Option<StoreErrorName> {
    match error {
        TransactionLogError::Domain(error) => Some(store_error_name(error)),
        TransactionLogError::Driver(_) => None,
    }
}
