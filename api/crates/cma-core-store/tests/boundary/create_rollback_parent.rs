use cma_core_store::create_rollback::terminal_parent::{
    terminal_parent_matches, terminal_parent_step, CreateRollbackParent, CreateRollbackParentStep,
    CreateRollbackSnapshot,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn rollback_parent_locks_only_the_live_owner_row() {
    use CreateRollbackParentStep::*;
    use CreateRollbackSnapshot::{OwnerLock, Parent, Status};
    let step = terminal_parent_step::<u64>;
    assert!(matches!(step(Parent(None)), Conflict));
    assert!(matches!(step(Parent(Some(41))), DecodeStatus(41)));
    assert!(matches!(
        step(Status {
            row: 41,
            status: SandboxStatus::Provisioning
        }),
        CheckProvisioningParent(41)
    ));
    assert!(matches!(
        step(Status {
            row: 41,
            status: SandboxStatus::Failed
        }),
        DecodeTerminalCustody(41)
    ));
    assert!(matches!(
        step(OwnerLock {
            row: 41,
            matched: 1
        }),
        Locked(41)
    ));
    assert!(matches!(
        step(OwnerLock {
            row: 41,
            matched: 0
        }),
        Conflict
    ));
    assert!(matches!(
        step(OwnerLock {
            row: 41,
            matched: 2
        }),
        Conflict
    ));
}

#[test]
fn rollback_parent_keeps_owner_origin_revision_runtime_and_home() {
    let runtime = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-version".into(),
        provision_generation: Some(7),
        bound_at: "fixture-time".into(),
    };
    let changed_runtime = RuntimeBinding {
        bound_at: "changed-time".into(),
        ..runtime.clone()
    };
    let original = || CreateRollbackParent {
        owner: "owner",
        origin: Some(("lifecycle", "fixture")),
        revision: 7,
        runtime: Some(&runtime),
        home: Some(&("fixture-request", "original-receipt")),
    };
    let same = |left: &(&str, &str), right: &(&str, &str)| left == right;
    let unreachable = |_: &(&str, &str), _: &(&str, &str)| panic!("Home comparison was reached");

    assert!(terminal_parent_matches(&original(), &original(), same));
    for changed in [
        CreateRollbackParent {
            owner: "other-owner",
            ..original()
        },
        CreateRollbackParent {
            origin: Some(("trigger", "fixture")),
            ..original()
        },
        CreateRollbackParent {
            revision: 8,
            ..original()
        },
        CreateRollbackParent {
            runtime: Some(&changed_runtime),
            ..original()
        },
        CreateRollbackParent {
            home: None,
            ..original()
        },
    ] {
        assert!(!terminal_parent_matches(&original(), &changed, unreachable));
    }
    let changed = CreateRollbackParent {
        home: Some(&("fixture-request", "changed-receipt")),
        ..original()
    };
    assert!(!terminal_parent_matches(&original(), &changed, same));

    let absent = CreateRollbackParent {
        home: None,
        ..original()
    };
    assert!(terminal_parent_matches(&absent, &absent, unreachable));
}
