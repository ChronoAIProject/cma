//! One value of every store error, for the translations that must tell them apart.
use layer2_core::budget::BudgetError;
use layer2_core::sandbox::{
    store::SandboxStoreError, SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus,
};

/// An error of the driver whose text names this reason. A custom error does not show its own.
pub fn driver_error(reason: &str) -> mongodb::error::Error {
    std::io::Error::other(reason.to_owned()).into()
}

macro_rules! errors {
    ($($error:ident $(($($part:expr),*))? $({$($field:ident: $value:expr),*})?),* $(,)?) => {
        /// Every error with its name.
        pub fn every_store_error() -> Vec<(&'static str, SandboxStoreError)> {
            vec![$((
                stringify!($error),
                SandboxStoreError::$error $(($($part),*))? $({$($field: $value),*})?,
            )),*]
        }

        // An error without a value above fails to compile here.
        fn name(error: &SandboxStoreError) -> &'static str {
            match error {
                $(SandboxStoreError::$error { .. } => stringify!($error),)*
            }
        }
    };
}

errors! {
    AccountDeletionInProgress,
    Budget(BudgetError::OwnerExhausted),
    AdmissionPaused,
    CreditRestricted,
    SessionCapacityUnavailable,
    TransactionCleanupCapacityExhausted,
    NotFound,
    Duplicate,
    Conflict,
    AuthorityEnded,
    CheckpointInProgress,
    LifecycleBusy {
        status: SandboxStatus::Pausing,
        reason: SandboxLifecycleBlocker::WorkInProgress
    },
    SequenceConflict,
    CaptureAdvanced,
    CommandOutputMismatch,
    AgentLogCapacityExceeded,
    LimitReached { limit: 2, live: 2, usage: SandboxQuotaUsage::default() },
    GlobalCapacityReached,
    SandboxNotReady,
    RetainedRuntimeUnverified,
    WorkspaceRemovalSandboxPaused,
    WorkspaceNameConflict,
    WorkspaceLimitReached { limit: 2, live: 2 },
    WorkspaceHasLiveAgents,
    WorkspaceOriginConflict,
    WorkspaceRecoveryConflict,
    SandboxOriginConflict,
    WorkspaceNotReady,
    AgentLimitReached { limit: 2, live: 2 },
    FirstMessageAttributionInvalid,
    AgentCreationConflict,
    InvalidPage,
    InvalidTransaction("invariant"),
    Unavailable("detail".into()),
    AgentMessageUpdateUnpublished("detail".into()),
    Corrupt("detail".into()),
}

#[test]
fn every_store_error_has_one_value() {
    let errors = every_store_error();
    let mut names: Vec<_> = errors.iter().map(|(name, _)| *name).collect();
    assert!(errors.iter().all(|(stored, error)| *stored == name(error)));
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), errors.len());
}
