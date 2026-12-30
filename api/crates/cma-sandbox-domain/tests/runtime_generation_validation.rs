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
