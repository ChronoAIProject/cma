use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_forward_revision, create_reservation_recovery, create_slot_release_origin,
    CreatePublicationAttempt, CreateReservationRecovery,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

#[test]
fn forward_revision_is_checked_under_the_original_parent() {
    use OpExecPhase::{Executing, FencingRollback};
    use SandboxStatus::{Active, Provisioning};

    for (parent, phase, status, generation, revision, expected) in [
        ("original", Executing, Provisioning, 1, 40, Some(41)),
        (
            "original",
            Executing,
            Provisioning,
            1,
            u64::MAX - 1,
            Some(u64::MAX),
        ),
        ("original", Executing, Provisioning, 1, u64::MAX, None),
        ("foreign", Executing, Provisioning, 1, 40, None),
        ("original", FencingRollback, Provisioning, 1, 40, None),
        ("original", Executing, Active, 1, 40, None),
        ("original", Executing, Provisioning, 0, 40, None),
        ("original", Executing, Provisioning, 2, 40, None),
    ] {
        assert_eq!(
            create_forward_revision("original", parent, phase, status, generation, revision),
            expected,
        );
    }
}

#[test]
fn rollback_releases_only_the_original_create_slot() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};

    let parent = OperationResource::Sandbox;
    let child = OperationResource::Workspace("workspace".into());
    for (resource, kind, phase, operation, admitted, current, expected) in [
        (
            &parent,
            ProvisionSandbox,
            FencingRollback,
            "create",
            17,
            18,
            Some(("create", 17)),
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "claim",
            18,
            18,
            Some(("claim", 18)),
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "claim",
            19,
            18,
            None,
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "claim",
            0,
            18,
            None,
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "",
            17,
            18,
            None,
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            Executing,
            "claim",
            17,
            18,
            None,
        ),
        (
            &parent,
            ReviveSandbox,
            FencingRollback,
            "claim",
            17,
            18,
            None,
        ),
        (
            &child,
            ProvisionSandbox,
            FencingRollback,
            "create",
            17,
            18,
            None,
        ),
    ] {
        assert_eq!(
            create_slot_release_origin(resource, kind, phase, operation, admitted, current),
            expected,
        );
    }
}

#[test]
fn reservation_recovery_requires_current_or_older_custody_and_the_original_operation() {
    use CreateReservationRecovery::{CheckRunning, Invalid, Recover, Withhold};

    let current = CreatePublicationAttempt {
        operation: "create",
        member: "current",
        fence: 18,
        epoch: 10,
        deadline_ms: 31_000,
    };
    let older = CreatePublicationAttempt {
        member: "old",
        fence: 17,
        ..current
    };
    let wrong_deadline = CreatePublicationAttempt {
        deadline_ms: 31_001,
        ..older
    };
    let foreign_at_same_fence = CreatePublicationAttempt { fence: 18, ..older };
    let future_epoch = CreatePublicationAttempt {
        epoch: 11,
        ..current
    };
    let wrong_operation = CreatePublicationAttempt {
        operation: "another",
        ..older
    };
    let invalid = CreatePublicationAttempt { epoch: 0, ..older };
    for (earlier, running, expected) in [
        (older, None, CheckRunning),
        (older, Some(false), Recover),
        (older, Some(true), Withhold),
        (current, Some(false), Recover),
        (wrong_deadline, None, CheckRunning),
        (wrong_deadline, Some(false), Withhold),
        (wrong_operation, Some(false), Withhold),
        (foreign_at_same_fence, None, Withhold),
        (future_epoch, None, Withhold),
        (invalid, None, Invalid),
    ] {
        assert_eq!(
            create_reservation_recovery(current, earlier, running),
            expected
        );
    }
}
