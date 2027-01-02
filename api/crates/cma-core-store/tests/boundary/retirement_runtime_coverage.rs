use std::cell::RefCell;

use cma_core_store::sandbox_storage::retirement_runtime_coverage::{
    validate_retirement_runtime_coverage, RetirementRuntimeEvidence, UncoveredRetirementRuntime,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

#[test]
fn checks_runtime_and_provision_in_original_order() {
    let runtime = |id: &str| RuntimeBinding {
        boot_id: None,
        runtime_id: id.into(),
        runtime_version: "v1".into(),
        provision_generation: Some(17),
        bound_at: "2030-01-02T03:04:05Z".into(),
    };
    let current = runtime("native-current");
    let suspended = runtime("native-suspended");
    let reservation = (17_u64, "provision-original");
    let calls = RefCell::new(Vec::new());

    let check = |ids: &[String], recorded: &[u64], op, legacy_current, legacy_suspended, legacy_provision| {
        calls.borrow_mut().clear();
        validate_retirement_runtime_coverage(
            RetirementRuntimeEvidence {
                current: Some(&current),
                suspended: Some(&suspended),
                native_runtime_ids: ids,
                provision: Some((&reservation, reservation.0, reservation.1)),
                operation: op,
                reservation_generations: recorded,
            },
            |binding| {
                if binding == &current {
                    calls.borrow_mut().push("legacy-current");
                    legacy_current
                } else {
                    assert_eq!(binding, &suspended);
                    calls.borrow_mut().push("legacy-suspended");
                    legacy_suspended
                }
            },
            |value| {
                assert_eq!(value, &reservation);
                calls.borrow_mut().push("legacy-provision");
                legacy_provision
            },
        )
    };
    let native = ["native-current".to_owned(), "native-suspended".to_owned()];
    let foreign = ["native-current-other".to_owned(), "native-suspended-other".to_owned()];
    let original = Some("provision-original");
    assert_eq!(check(&foreign, &[17], original, false, false, false), Err(UncoveredRetirementRuntime::Current));
    assert_eq!(*calls.borrow(), ["legacy-current"]);

    assert_eq!(check(&foreign, &[17], original, true, false, false), Err(UncoveredRetirementRuntime::Suspended));
    assert_eq!(*calls.borrow(), ["legacy-current", "legacy-suspended"]);

    assert_eq!(check(&foreign, &[18], original, true, true, false), Err(UncoveredRetirementRuntime::Provision));
    assert_eq!(*calls.borrow(), ["legacy-current", "legacy-suspended", "legacy-provision"]);

    assert_eq!(check(&native, &[18, 17], original, false, false, false), Ok(()));
    assert!(calls.borrow().is_empty());

    assert_eq!(check(&native, &[17], Some("provision-other"), false, false, true), Ok(()));
    assert_eq!(*calls.borrow(), ["legacy-provision"]);

    assert_eq!(check(&native, &[17], None, false, false, false), Err(UncoveredRetirementRuntime::Provision));
    assert_eq!(*calls.borrow(), ["legacy-provision"]);

    assert_eq!(
        validate_retirement_runtime_coverage(
            RetirementRuntimeEvidence::<()> {
                current: None,
                suspended: None,
                native_runtime_ids: &[],
                provision: None,
                operation: None,
                reservation_generations: &[],
            },
            |_| panic!("absent runtime may not read history"),
            |_| panic!("absent reservation may not read history"),
        ),
        Ok(()),
    );
}
