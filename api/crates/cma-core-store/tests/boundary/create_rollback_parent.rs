use cma_core_store::create_rollback::terminal_parent::{
    rollback_parent_matches, terminal_parent_step, CreateRollbackParentStep, CreateRollbackSnapshot,
};
use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::{RuntimeBinding, SandboxHome, SandboxOrigin};
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy};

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
    let mut original = super::retained_decisions::sandbox();
    original.origin = SandboxOrigin::Lifecycle {
        operation_id: "original".into(),
    };
    let home = SandboxHome::reserve(
        &original.id,
        HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "standard".into(),
            capacity_gib: 20,
            template_name: "fixture".into(),
            template_generation: "original".into(),
        },
    )
    .unwrap();
    original.lifecycle.home = Some(Box::new(home));
    original.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-version".into(),
        provision_generation: Some(7),
        bound_at: "fixture-time".into(),
    });
    assert!(rollback_parent_matches(&original, &original.clone()));

    let mut changed = original.clone();
    changed.owner.0 = "other-owner".into();
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.origin = SandboxOrigin::Trigger {
        launch_id: "original".into(),
    };
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.revision += 1;
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.runtime.as_mut().unwrap().bound_at = "other-time".into();
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.lifecycle.home.as_mut().unwrap().released = true;
    assert!(!rollback_parent_matches(&original, &changed));
}
