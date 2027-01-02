use cma_core_store::sandbox_storage::retirement_home_history::*;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_types::operation_keys::CompensationDebtKind;
use layer3_adapter::agent_sandbox::NativePoolMember;

#[test]
fn original_home_routes() {
    assert_eq!(
        retirement_native_runtime_identity(Some((Some("member"), "pod-uid"))),
        Some(("member", "pod-uid")),
    );
    assert_eq!(
        retirement_native_runtime_identity(Some((None, "pod-uid"))),
        None
    );
    assert_eq!(retirement_native_runtime_identity(None), None);
    assert_eq!(
        retirement_combined_home(Some((17, true)), Some(19)),
        Some((17, 19))
    );
    assert_eq!(retirement_combined_home(Some((17, false)), Some(19)), None);
    assert_eq!(
        retirement_combined_home(Some((17, true)), None::<u64>),
        None
    );
    assert_eq!(
        retirement_combined_home(None::<(u64, bool)>, Some(19)),
        None
    );
    assert_eq!(
        retirement_confirmed_home_identity(Some((Some("member"), "pod-uid")), ("storage", "pvc")),
        Some(("member", "pod-uid")),
    );
    assert_eq!(
        retirement_confirmed_home_identity(None, ("storage", "pvc")),
        Some(("storage", "pvc")),
    );
    assert_eq!(
        retirement_confirmed_home_identity(Some((None, "pod-uid")), ("storage", "pvc")),
        None,
    );
    assert!(matches!(
        retirement_home_reservation(true, Some(17), 19),
        RetirementHomeReservation::Retained(17),
    ));
    assert!(matches!(
        retirement_home_reservation(false, None::<u64>, 19),
        RetirementHomeReservation::Unconfirmed(19),
    ));
    assert!(matches!(
        retirement_home_reservation(true, None::<u64>, 19),
        RetirementHomeReservation::Absent,
    ));
    let complete = RetirementLegacyHome::<u64, u64>::Confirmed(17);
    let reserved = RetirementLegacyHome::<u64, u64>::Reservation(23);
    let dispatched = RetirementLegacyHome::<u64, u64>::Dispatched;
    assert!(matches!(
        retirement_home_payload_source(Some(19), complete),
        RetirementHomePayload::Grouped(19),
    ));
    assert!(matches!(
        retirement_home_payload_source(None::<u64>, complete),
        RetirementHomePayload::Confirmed(17),
    ));
    assert!(matches!(
        retirement_home_payload_source(None::<u64>, reserved),
        RetirementHomePayload::Reservation(23),
    ));
    assert!(matches!(
        retirement_home_payload_source(None::<u64>, dispatched),
        RetirementHomePayload::NoLegacyForm,
    ));
}

#[test]
fn exact_cleanup_authority() {
    assert!(retirement_optional_home_identity(None, Some("new")));
    assert!(retirement_optional_home_identity(Some("old"), Some("old")));
    assert!(!retirement_optional_home_identity(Some("old"), Some("new")));
    assert!(!retirement_optional_home_identity(Some("old"), None));
    assert!(retirement_cleanup_claim(
        "claim",
        "uid",
        None,
        "claim",
        "uid",
        Some("member")
    ));
    assert!(!retirement_cleanup_claim(
        "wrong",
        "uid",
        None,
        "claim",
        "uid",
        Some("member")
    ));
    assert!(!retirement_cleanup_claim(
        "claim",
        "wrong",
        None,
        "claim",
        "uid",
        Some("member")
    ));
    assert!(!retirement_cleanup_claim(
        "claim",
        "uid",
        Some("wrong"),
        "claim",
        "uid",
        Some("member"),
    ));
    assert!(retirement_cleanup_member("pod", None, "pod", Some("pvc")));
    assert!(!retirement_cleanup_member(
        "wrong",
        None,
        "pod",
        Some("pvc")
    ));
    let member = |name: &str, uid: &str| NativePoolMember {
        name: name.into(),
        uid: uid.into(),
        pvc_uid: None,
    };
    let members = [
        member("other", "front-uid"),
        member("member", "original-uid"),
        member("member", "later-uid"),
    ];
    assert_eq!(retirement_cleanup_member_index(&members, "member"), Some(1));
    assert_eq!(retirement_cleanup_member_index(&members, "missing"), None);
    assert!(!retirement_cleanup_member(
        "pod",
        Some("wrong"),
        "pod",
        Some("pvc")
    ));
}

#[test]
fn ordered_history_and_coverage() {
    assert!(retirement_historical_credential_key(
        Some("original"),
        "original"
    ));
    assert!(!retirement_historical_credential_key(
        Some("foreign"),
        "original"
    ));
    assert!(!retirement_historical_credential_key(None, "original"));
    let superseded = [19, 23];
    let observed = |index| retirement_home_at(Some(&17), &superseded, Some(&29), index);
    assert!(matches!(
        observed(0),
        Some(RetirementHomeSource::Current(&17))
    ));
    assert!(matches!(
        observed(1),
        Some(RetirementHomeSource::Superseded(&19))
    ));
    assert!(matches!(
        observed(2),
        Some(RetirementHomeSource::Superseded(&23))
    ));
    assert!(matches!(
        observed(3),
        Some(RetirementHomeSource::Detached(&29))
    ));
    assert!(observed(4).is_none());
    assert!(matches!(
        retirement_home_at(None, &superseded, Some(&29), 0),
        Some(RetirementHomeSource::Superseded(&19)),
    ));
    assert!(!retirement_inspect_home(true, true, false, false));
    assert!(!retirement_inspect_home(false, false, false, true));
    assert!(retirement_inspect_home(false, false, true, true));
    assert!(retirement_inspect_home(false, true, false, true));
    assert!(retirement_inspect_home(false, false, false, false));
    assert_eq!(
        retirement_home_dispatch(true, 0, false),
        RetirementHomeDispatch::KeepTargets
    );
    assert_eq!(
        retirement_home_dispatch(false, 1, false),
        RetirementHomeDispatch::KeepTargets
    );
    assert_eq!(
        retirement_home_dispatch(false, 0, true),
        RetirementHomeDispatch::ReadCurrentDispatch
    );
    assert_eq!(
        retirement_home_dispatch(false, 0, false),
        RetirementHomeDispatch::UncoveredHome
    );
    assert!(retirement_historical_credential(Some(17), 1, 0, true));
    assert!(retirement_historical_credential(None, 0, 1, false));
    assert!(!retirement_historical_credential(None, 0, 2, true));
    assert!(!retirement_historical_credential(Some(17), 2, 0, true));
    assert!(retirement_provision_covered(
        Some((17, "original")),
        Some("original"),
        17
    ));
    assert!(!retirement_provision_covered(
        Some((17, "original")),
        Some("different"),
        17
    ));
    assert!(!retirement_provision_covered(
        Some((17, "original")),
        Some("original"),
        19
    ));
    assert!(!retirement_provision_covered(
        Some((17, "original")),
        None,
        17
    ));
    assert!(retirement_dispatch_lease(
        Some("provisioning"),
        MajorOpKind::ProvisionSandbox
    ));
    assert!(retirement_dispatch_lease(
        Some("failed"),
        MajorOpKind::ProvisionSandbox
    ));
    assert!(!retirement_dispatch_lease(
        Some("ready"),
        MajorOpKind::ProvisionSandbox
    ));
    assert!(!retirement_dispatch_lease(
        None,
        MajorOpKind::ProvisionSandbox
    ));
    assert!(!retirement_dispatch_lease(
        Some("failed"),
        MajorOpKind::RetireSandbox
    ));
    for (kind, tagged, expected) in [
        (
            CompensationDebtKind::HomeStorageRelease,
            false,
            RetirementHistoryRecord::Home,
        ),
        (
            CompensationDebtKind::CredentialRevoke,
            false,
            RetirementHistoryRecord::MigratedCredential,
        ),
        (
            CompensationDebtKind::CredentialRevoke,
            true,
            RetirementHistoryRecord::CredentialTargets,
        ),
        (
            CompensationDebtKind::ChannelUnbind,
            true,
            RetirementHistoryRecord::Ignore,
        ),
        (
            CompensationDebtKind::PoolClaimCleanup,
            false,
            RetirementHistoryRecord::Ignore,
        ),
    ] {
        assert_eq!(retirement_history_record(kind, tagged), expected);
    }
    assert_eq!(
        retirement_migrated_credential_history(true, false, false, (true, false)),
        Some((true, false))
    );
    assert_eq!(
        retirement_migrated_credential_history(true, false, true, (false, false)),
        Some((false, true))
    );
    assert_eq!(
        retirement_migrated_credential_history(true, true, false, (false, false)),
        Some((true, true))
    );
    assert_eq!(
        retirement_migrated_credential_history(false, true, true, (false, false)),
        None
    );
}

#[test]
fn detached_home_custody() {
    let dispatch =
        |operation, fence| retirement_detached_dispatch(operation, "original", fence, 17);
    assert_eq!(
        dispatch(Some("wrong"), None),
        RetirementDetachedDispatch::Refused
    );
    assert_eq!(dispatch(None, None), RetirementDetachedDispatch::Refused);
    assert_eq!(
        dispatch(Some("original"), None),
        RetirementDetachedDispatch::ReadFence
    );
    assert_eq!(
        dispatch(Some("original"), Some(19)),
        RetirementDetachedDispatch::Refused
    );
    assert_eq!(
        dispatch(Some("original"), Some(17)),
        RetirementDetachedDispatch::ReadAllocation
    );
    assert!(matches!(
        retirement_detached_source(Some(19), true),
        RetirementDetachedSource::Stored(19)
    ));
    assert!(matches!(
        retirement_detached_source(None::<u64>, true),
        RetirementDetachedSource::AlreadyPublished
    ));
    assert!(matches!(
        retirement_detached_source(None::<u64>, false),
        RetirementDetachedSource::Missing
    ));
    let expected = ("claim", 17, "pool");
    assert!(retirement_adopted_home_request(expected, expected));
    for wrong in [
        ("foreign", 17, "pool"),
        ("claim", 19, "pool"),
        ("claim", 17, "foreign"),
    ] {
        assert!(!retirement_adopted_home_request(wrong, expected));
    }
    assert!(retirement_adopted_home_member(
        Some("member"),
        Some("member")
    ));
    assert!(retirement_adopted_home_member(Some("member"), None));
    assert!(!retirement_adopted_home_member(
        Some("foreign"),
        Some("member")
    ));
    assert!(!retirement_adopted_home_member(Some(""), None));
    assert!(!retirement_adopted_home_member(None, None));
    let original = RetirementDetachedIdentity {
        claim_name: "claim",
        claim_uid: "claim-uid",
        sandbox_name: Some("sandbox"),
        sandbox_uid: "sandbox-uid",
        pvc_name: "pvc",
        pvc_uid: "pvc-uid",
        pool_id: "pool",
        image: "image",
    };
    assert!(retirement_detached_identity(original, original));
    for wrong in [
        RetirementDetachedIdentity {
            claim_name: "foreign",
            ..original
        },
        RetirementDetachedIdentity {
            claim_uid: "foreign",
            ..original
        },
        RetirementDetachedIdentity {
            sandbox_name: Some("foreign"),
            ..original
        },
        RetirementDetachedIdentity {
            sandbox_name: None,
            ..original
        },
        RetirementDetachedIdentity {
            sandbox_uid: "foreign",
            ..original
        },
        RetirementDetachedIdentity {
            pvc_name: "foreign",
            ..original
        },
        RetirementDetachedIdentity {
            pvc_uid: "foreign",
            ..original
        },
        RetirementDetachedIdentity {
            pool_id: "foreign",
            ..original
        },
        RetirementDetachedIdentity {
            image: "foreign",
            ..original
        },
    ] {
        assert!(!retirement_detached_identity(wrong, original));
    }
}
