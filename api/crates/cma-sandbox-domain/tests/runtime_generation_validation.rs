use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::runtime_generation_validation::runtime_generation_record_allowed as allows;
use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;

#[test]
fn runtime_generation_rejects_overlapping_or_unowned_reservations() {
    let reservation = SandboxRuntimeProvisionReservation {
        operation_id: "recovery".into(),
        generation: 3,
    };
    let current = ActiveOpLease::successor(
        None,
        "recovery".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    let mut runtime = RuntimeBinding {
        boot_id: None,
        runtime_id: "handle".into(),
        runtime_version: "image".into(),
        provision_generation: Some(3),
        bound_at: "time".into(),
    };
    assert!(allows(None, 0, None, None));
    assert!(allows(None, 3, Some(&reservation), Some(&current)));
    assert!(!allows(None, 3, Some(&reservation), None));
    assert!(!allows(None, 4, Some(&reservation), Some(&current)));
    assert!(!allows(
        Some(&runtime),
        3,
        Some(&reservation),
        Some(&current)
    ));
    assert!(allows(Some(&runtime), 3, None, None));
    assert!(!allows(Some(&runtime), 2, None, None));
    runtime.provision_generation = Some(0);
    assert!(!allows(Some(&runtime), 3, None, None));
    runtime.provision_generation = None;
    assert!(allows(Some(&runtime), 0, None, None));
}

#[test]
fn adoption_preserves_replay_and_requires_exact_binding_before_update() {
    use cma_sandbox_domain::runtime_generation_validation::{
        plan_runtime_adoption, RuntimeAdoptionPlan,
    };
    let observed = RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: None,
        bound_at: "original".into(),
    };
    assert_eq!(
        plan_runtime_adoption(Some(&observed), &observed, 3, Some(1), 5, 7),
        RuntimeAdoptionPlan::Update {
            generation_high_water: 5,
            next_revision: 8
        }
    );
    assert_eq!(
        plan_runtime_adoption(Some(&observed), &observed, 3, Some(1), 2, 7),
        RuntimeAdoptionPlan::Update {
            generation_high_water: 3,
            next_revision: 8
        }
    );
    assert_eq!(
        plan_runtime_adoption(Some(&observed), &observed, 3, Some(1), 2, u64::MAX),
        RuntimeAdoptionPlan::Refuse
    );
    assert_eq!(
        plan_runtime_adoption(Some(&observed), &observed, 0, Some(1), 2, 7),
        RuntimeAdoptionPlan::Refuse
    );
    assert_eq!(
        plan_runtime_adoption(Some(&observed), &observed, 3, None, 2, 7),
        RuntimeAdoptionPlan::Refuse
    );
    let mut changed = observed.clone();
    changed.bound_at.push('x');
    assert_eq!(
        plan_runtime_adoption(Some(&observed), &changed, 3, Some(1), 2, 7),
        RuntimeAdoptionPlan::Refuse
    );
    changed = observed.clone();
    changed.provision_generation = Some(3);
    assert_eq!(
        plan_runtime_adoption(Some(&changed), &changed, 3, Some(1), 2, u64::MAX),
        RuntimeAdoptionPlan::Replay
    );
    assert_eq!(
        plan_runtime_adoption(Some(&changed), &changed, 4, Some(1), 2, 7),
        RuntimeAdoptionPlan::Refuse
    );
}

#[test]
fn runtime_boot_requires_unreleased_home_receipt() {
    use cma_sandbox_domain::runtime_generation_validation::{
        runtime_boot_custody_allowed, RuntimeHomeCustody,
    };

    let mut runtime = RuntimeBinding {
        boot_id: None,
        runtime_id: "handle".into(),
        runtime_version: "image".into(),
        provision_generation: None,
        bound_at: "time".into(),
    };
    assert!(runtime_boot_custody_allowed(None, None));
    assert!(runtime_boot_custody_allowed(Some(&runtime), None));

    runtime.boot_id = Some("00000000000000000000000000000001".into());
    assert!(!runtime_boot_custody_allowed(
        Some(&runtime),
        Some(RuntimeHomeCustody { released: false, has_receipt: true }),
    ));
    runtime.provision_generation = Some(1);
    assert!(!runtime_boot_custody_allowed(Some(&runtime), None));
    for released in [false, true] {
        for has_receipt in [false, true] {
            assert_eq!(
                runtime_boot_custody_allowed(
                    Some(&runtime),
                    Some(RuntimeHomeCustody { released, has_receipt }),
                ),
                !released && has_receipt,
            );
        }
    }
    runtime.boot_id = Some("0000000000000000000000000000000A".into());
    assert!(!runtime_boot_custody_allowed(
        Some(&runtime),
        Some(RuntimeHomeCustody { released: false, has_receipt: true }),
    ));
}
