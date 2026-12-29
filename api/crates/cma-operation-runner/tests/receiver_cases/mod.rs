use cma_operation_runner::receiver::{
    drain_outcome_to_publish, matches_revive_replacement, require_retryable, DrainCause,
    HandoffFailure, ReceiverIdentity, ReviveFrom,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    ownership::OwnershipError,
};

#[test]
fn revive_requires_exact_home_and_runtime_with_a_fresh_boot() {
    let replacement = || ReceiverIdentity {
        runtime: "runtime",
        boot: "new",
        home: "home",
    };
    let source = ReviveFrom::RetainedRuntime {
        runtime: "runtime",
        boot: "old",
        home: "home",
    };
    let check = matches_revive_replacement;
    let revive = MajorOpKind::ReviveSandbox;
    let executing = OpExecPhase::Executing;
    assert!(check(revive, executing, 2, source, replacement()));
    assert!(check(
        revive,
        executing,
        2,
        ReviveFrom::Allocation,
        replacement()
    ));
    assert!(!check(
        revive,
        executing,
        2,
        ReviveFrom::AgentSlot,
        replacement()
    ));
    assert!(!check(revive, executing, 0, source, replacement()));
    assert!(!check(
        revive,
        OpExecPhase::FencingRollback,
        2,
        source,
        replacement()
    ));
    assert!(!check(
        MajorOpKind::ProvisionSandbox,
        executing,
        2,
        source,
        replacement()
    ));
    for denied in [
        ReceiverIdentity {
            boot: "old",
            ..replacement()
        },
        ReceiverIdentity {
            runtime: "other",
            ..replacement()
        },
        ReceiverIdentity {
            home: "other",
            ..replacement()
        },
        ReceiverIdentity {
            home: "",
            ..replacement()
        },
    ] {
        assert!(!check(revive, executing, 2, source, denied));
    }
}

#[test]
fn retry_preserves_the_original_failure_payload() {
    let unavailable = || OwnershipError::Unavailable("write uncertain".into());
    assert_eq!(
        require_retryable(
            HandoffFailure::ReceiverUnavailable("ack pending".into()),
            false
        ),
        Ok(OwnershipError::Unavailable("ack pending".into()))
    );
    assert_eq!(
        require_retryable(HandoffFailure::Ownership(unavailable()), false),
        Err(unavailable())
    );
    assert_eq!(
        require_retryable(HandoffFailure::Ownership(unavailable()), true),
        Ok(unavailable())
    );
    assert_eq!(
        require_retryable(HandoffFailure::Ownership(OwnershipError::Stale), true),
        Err(OwnershipError::Stale)
    );
}

#[test]
fn drain_labels_and_first_outcome_are_exact() {
    for (cause, expected) in [
        (DrainCause::PreStop, "prestop"),
        (DrainCause::Shutdown, "shutdown"),
        (DrainCause::OwnershipFailure, "ownership_failure"),
        (DrainCause::HttpFailure, "http_failure"),
        (DrainCause::StartupStalled, "startup_stalled"),
    ] {
        assert_eq!(cause.label(), expected);
    }
    assert_eq!(
        drain_outcome_to_publish(&None, Err::<(), _>("first")),
        Some(Err("first"))
    );
    assert_eq!(drain_outcome_to_publish(&Some(Err("first")), Ok(())), None);
}
