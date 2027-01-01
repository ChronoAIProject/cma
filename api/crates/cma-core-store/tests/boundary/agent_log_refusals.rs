//! One sample of every store refusal, for the functions that name a refusal for a proved rule.
use layer2_core::{
    budget::BudgetError,
    sandbox::{
        store::SandboxStoreError, SandboxLifecycleBlocker, SandboxQuotaUsage, SandboxStatus,
    },
};

/// A refusal without a sample does not compile, because the match names every kind.
macro_rules! refusals {
    ($($kind:ident = $value:expr;)*) => {
        pub fn every_refusal() -> Vec<(&'static str, SandboxStoreError)> {
            use SandboxStoreError::*;
            vec![$((stringify!($kind), $value)),*]
        }

        fn kind_name(refusal: &SandboxStoreError) -> &'static str {
            match refusal {
                $(SandboxStoreError::$kind { .. } => stringify!($kind),)*
            }
        }
    };
}

refusals! {
    AccountDeletionInProgress = AccountDeletionInProgress;
    Budget = Budget(BudgetError::Unavailable);
    CreditRestricted = CreditRestricted;
    AdmissionPaused = AdmissionPaused;
    SessionCapacityUnavailable = SessionCapacityUnavailable;
    TransactionCleanupCapacityExhausted = TransactionCleanupCapacityExhausted;
    NotFound = NotFound;
    Duplicate = Duplicate;
    Conflict = Conflict;
    AuthorityEnded = AuthorityEnded;
    CheckpointInProgress = CheckpointInProgress;
    LifecycleBusy = LifecycleBusy { status: SandboxStatus::Active, reason: SandboxLifecycleBlocker::NotPaused };
    SequenceConflict = SequenceConflict;
    CaptureAdvanced = CaptureAdvanced;
    CommandOutputMismatch = CommandOutputMismatch;
    AgentLogCapacityExceeded = AgentLogCapacityExceeded;
    LimitReached = LimitReached { limit: 1, live: 1, usage: SandboxQuotaUsage { active: 1, retiring_charged: 0, retiring_released: 0 } };
    GlobalCapacityReached = GlobalCapacityReached;
    SandboxNotReady = SandboxNotReady;
    RetainedRuntimeUnverified = RetainedRuntimeUnverified;
    WorkspaceRemovalSandboxPaused = WorkspaceRemovalSandboxPaused;
    WorkspaceNameConflict = WorkspaceNameConflict;
    WorkspaceLimitReached = WorkspaceLimitReached { limit: 1, live: 1 };
    WorkspaceHasLiveAgents = WorkspaceHasLiveAgents;
    WorkspaceOriginConflict = WorkspaceOriginConflict;
    WorkspaceRecoveryConflict = WorkspaceRecoveryConflict;
    SandboxOriginConflict = SandboxOriginConflict;
    WorkspaceNotReady = WorkspaceNotReady;
    AgentLimitReached = AgentLimitReached { limit: 1, live: 1 };
    FirstMessageAttributionInvalid = FirstMessageAttributionInvalid;
    AgentCreationConflict = AgentCreationConflict;
    InvalidPage = InvalidPage;
    InvalidTransaction = InvalidTransaction("transaction");
    Unavailable = Unavailable("unavailable".into());
    AgentMessageUpdateUnpublished = AgentMessageUpdateUnpublished("update".into());
    Corrupt = Corrupt("corrupt".into());
}

/// Compare what a function names each refusal with one written table. A kind outside the table must give `other`.
pub fn assert_refusals(
    named: impl Fn(&SandboxStoreError) -> String,
    table: &[(&str, &str)],
    other: &str,
) {
    let refusals = every_refusal();
    for (kind, _) in table {
        assert!(
            refusals.iter().any(|(name, _)| name == kind),
            "unknown {kind}"
        );
    }
    for (kind, refusal) in &refusals {
        let expected = table
            .iter()
            .find(|(name, _)| name == kind)
            .map_or(other, |(_, expected)| expected);
        assert_eq!(named(refusal), expected, "{kind}");
    }
}

#[test]
fn every_sample_is_the_refusal_it_is_listed_as() {
    for (name, refusal) in every_refusal() {
        assert_eq!(kind_name(&refusal), name);
    }
}

#[test]
fn a_scan_and_an_audit_name_every_refusal() {
    use cma_core_store::{
        agent_log_segments::{
            audit::{rules::UnitResult, unit_result},
            TransactionLogError,
        },
        agent_log_storage::complete_scan::{rules::Failure, scan_failure},
    };
    let failure = |error: TransactionLogError| match scan_failure(&error) {
        Failure::Corrupt => "corrupt",
        Failure::Conflict => "conflict",
        Failure::Capacity => "capacity",
        Failure::Other => "other",
    };
    assert_refusals(
        |refusal| failure(refusal.clone().into()).into(),
        &[
            ("Corrupt", "corrupt"),
            ("SequenceConflict", "conflict"),
            ("AgentLogCapacityExceeded", "capacity"),
        ],
        "other",
    );
    let driver = mongodb::error::Error::custom("driver");
    assert_eq!(failure(TransactionLogError::Driver(driver)), "other");
    let unit = |result| match unit_result(&result) {
        UnitResult::Promoted => "promoted",
        UnitResult::Corrupt => "corrupt",
        UnitResult::SequenceConflict => "sequence",
        UnitResult::Failed => "failed",
    };
    assert_eq!(unit(Ok(())), "promoted");
    assert_refusals(
        |refusal| unit(Err(refusal.clone())).into(),
        &[("Corrupt", "corrupt"), ("SequenceConflict", "sequence")],
        "failed",
    );
}
