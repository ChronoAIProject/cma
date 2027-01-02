use std::cell::RefCell;

use cma_runtime_wire::home_volume::{HomeVolumePolicy, HomeVolumeRequest};
use cma_sandbox_contract::{
    home_validation::{
        HomeReceiptCheck, HomeValidationRefusal as Home, NativeClaimCheck, NativeClaimIdentity,
        NativeCleanupCheck, NativeHomeCheck, NativeHomeRefusal as Native, RetirementHomeOrigin,
        RetirementHomeRefusal, retirement_home_cleanup, validate_home_record,
        validate_native_home_record,
    },
    native_authority::ClaimField,
};

#[test]
fn home_checks_refuse_in_order_and_pass_original_native_error() {
    let calls = RefCell::new(Vec::new());
    let check = |request, sandbox, receipt, native: Result<(), u64>, cleaned, assigned, storage| {
        calls.borrow_mut().clear();
        let result = validate_home_record(
            || {
                calls.borrow_mut().push("request");
                request
            },
            ("sandbox", sandbox),
            Some(HomeReceiptCheck {
                validate: || {
                    calls.borrow_mut().push("receipt");
                    receipt
                },
                storage,
            }),
            Some(NativeHomeCheck {
                validate: || {
                    calls.borrow_mut().push("native");
                    native.err()
                },
                cleaned,
                assigned,
            }),
            true,
        );
        (result, calls.borrow().clone())
    };
    let assigned = Some(b"member".as_slice());
    let storage = b"home-member".as_slice();
    assert_eq!(
        check(false, "foreign", false, Err(7), false, None, storage),
        (Err(Home::Request), vec!["request"])
    );
    assert_eq!(
        check(true, "foreign", false, Err(7), false, None, storage),
        (Err(Home::Sandbox), vec!["request"])
    );
    assert_eq!(
        check(true, "sandbox", false, Err(7), false, None, storage),
        (Err(Home::Receipt), vec!["request", "receipt"])
    );
    for (native, cleaned, assigned, storage, expected) in [
        (Err(7), false, None, storage, Err(Home::Native(7))),
        (Ok(()), false, None, storage, Err(Home::Release)),
        (Ok(()), true, None, storage, Err(Home::Storage)),
        (
            Ok(()),
            true,
            assigned,
            b"home-member-extra",
            Err(Home::Storage),
        ),
        (Ok(()), true, assigned, storage, Ok(())),
    ] {
        assert_eq!(
            check(true, "sandbox", true, native, cleaned, assigned, storage),
            (expected, vec!["request", "receipt", "native"])
        );
    }
}

#[test]
fn native_checks_keep_request_and_claim_authority() {
    let home = HomeVolumeRequest {
        scope: None,
        volume_id: "volume".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "template".into(),
            template_generation: "generation".into(),
        },
    };
    let mut changed_home = home.clone();
    changed_home.sandbox_id = "other".into();
    let identity = NativeClaimIdentity {
        name: "claim",
        uid: "uid",
        assigned: Some("member"),
    };
    let calls = RefCell::new(Vec::new());
    let check = |request, requested, claim_field, version, cleanup_ok, cleanup_field, observed| {
        calls.borrow_mut().clear();
        let result = validate_native_home_record(
            || {
                calls.borrow_mut().push("request");
                request
            },
            vec![ClaimField::Number(7)],
            (&home, requested),
            Some(NativeClaimCheck {
                request_fields: vec![ClaimField::Number(claim_field)],
                identity,
                resource_version: version,
            }),
            Some(NativeCleanupCheck {
                validate: || {
                    calls.borrow_mut().push("cleanup");
                    cleanup_ok
                },
                request_fields: vec![ClaimField::Number(cleanup_field)],
                claim: observed,
            }),
            true,
        );
        (result, calls.borrow().clone())
    };
    for (request, requested, claim_field, version, expected) in [
        (false, &changed_home, 8, "", Native::Request),
        (true, &changed_home, 8, "", Native::Home),
        (true, &home, 8, "", Native::ClaimRequest),
        (true, &home, 7, "", Native::ClaimIdentity),
    ] {
        assert_eq!(
            check(request, requested, claim_field, version, false, 8, None),
            (Err(expected), vec!["request"])
        );
    }
    for (cleanup_ok, cleanup_field, observed, expected) in [
        (false, 8, None, Err(Native::Cleanup)),
        (true, 8, None, Err(Native::CleanupRequest)),
        (true, 7, None, Err(Native::CleanupClaim)),
        (
            true,
            7,
            Some(NativeClaimIdentity {
                uid: "other",
                ..identity
            }),
            Err(Native::CleanupClaim),
        ),
        (
            true,
            7,
            Some(NativeClaimIdentity {
                assigned: Some("other"),
                ..identity
            }),
            Err(Native::CleanupClaim),
        ),
        (true, 7, Some(identity), Ok(())),
    ] {
        assert_eq!(
            check(true, &home, 7, "1", cleanup_ok, cleanup_field, observed),
            (expected, vec!["request", "cleanup"])
        );
    }
    let missing = validate_native_home_record(
        || true,
        Vec::new(),
        (&home, &home),
        None,
        None::<NativeCleanupCheck<'_, fn() -> bool>>,
        true,
    );
    assert_eq!(missing, Err(Native::MissingCleanup));
}

#[test]
fn retirement_selection_preserves_original_request_claim_and_member() {
    let request = String::from("request");
    let claim = String::from("claim");
    let origin = |assigned| RetirementHomeOrigin {
        request: &request,
        claim: &claim,
        assigned,
        sandbox_uid: "pod-uid",
        pvc_uid: "pvc-uid",
    };
    assert!(matches!(
        retirement_home_cleanup::<String, String>(None),
        Err(RetirementHomeRefusal::MissingOrigin)
    ));
    assert!(matches!(
        retirement_home_cleanup(Some(origin(None))),
        Err(RetirementHomeRefusal::MissingName)
    ));
    let plan = retirement_home_cleanup(Some(origin(Some("member")))).unwrap();
    assert!(std::ptr::eq(plan.request, &request));
    assert!(std::ptr::eq(plan.claim, &claim));
    assert_eq!(
        (plan.name, plan.sandbox_uid, plan.pvc_uid),
        ("member", "pod-uid", "pvc-uid")
    );
}
