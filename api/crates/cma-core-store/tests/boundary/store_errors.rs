//! One sample of every store error, for the functions that tell some of them apart.
use layer2_core::sandbox::{
    store::SandboxStoreError, SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus,
};

/// An error of the driver whose text names this reason. A custom error does not show its own.
pub fn driver_error(reason: &str) -> mongodb::error::Error {
    std::io::Error::other(reason.to_owned()).into()
}

/// An error without a sample does not compile, because the match names every error.
macro_rules! store_errors {
    ($($kind:ident $(($value:expr))? $({ $($field:ident: $part:expr),* })?,)*) => {
        pub fn every_store_error() -> Vec<(&'static str, SandboxStoreError)> {
            vec![$((stringify!($kind), SandboxStoreError::$kind $(($value))? $({ $($field: $part),* })?)),*]
        }

        fn error_name(error: &SandboxStoreError) -> &'static str {
            match error {
                $(SandboxStoreError::$kind { .. } => stringify!($kind),)*
            }
        }
    };
}

store_errors! {
    AccountDeletionInProgress,
    Budget(layer2_core::budget::BudgetError::Unavailable),
    AdmissionPaused,
    SessionCapacityUnavailable,
    TransactionCleanupCapacityExhausted,
    NotFound,
    Duplicate,
    Conflict,
    AuthorityEnded,
    CheckpointInProgress,
    LifecycleBusy { status: SandboxStatus::Paused, reason: SandboxLifecycleBlocker::NotActive },
    SequenceConflict,
    CaptureAdvanced,
    CommandOutputMismatch,
    AgentLogCapacityExceeded,
    LimitReached { limit: 1, live: 1, usage: SandboxQuotaUsage::default() },
    GlobalCapacityReached,
    SandboxNotReady,
    RetainedRuntimeUnverified,
    WorkspaceRemovalSandboxPaused,
    WorkspaceNameConflict,
    WorkspaceLimitReached { limit: 1, live: 1 },
    WorkspaceHasLiveAgents,
    WorkspaceOriginConflict,
    WorkspaceRecoveryConflict,
    SandboxOriginConflict,
    WorkspaceNotReady,
    AgentLimitReached { limit: 1, live: 1 },
    FirstMessageAttributionInvalid,
    AgentCreationConflict,
    InvalidPage,
    InvalidTransaction("private detail"),
    Unavailable("private detail".into()),
    AgentMessageUpdateUnpublished("private detail".into()),
    Corrupt("private detail".into()),
}

#[test]
fn every_sample_is_the_error_it_is_listed_as() {
    let errors = every_store_error();
    assert_eq!(errors.len(), 35);
    for (name, error) in errors {
        assert_eq!(error_name(&error), name);
    }
}
