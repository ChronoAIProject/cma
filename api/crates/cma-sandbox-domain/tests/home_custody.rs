use cma_sandbox_domain::home_custody::{
    cleanup_claim_matches, home_storage_reference_matches, native_claim_identity_complete,
    native_claim_visible, native_cleanup_recorded,
    retained_home_attachment, validate_home_sandbox, validate_native_home_storage,
    NativeClaimIdentity, NativeClaimState,
};

#[test]
fn native_claim_and_cleanup_need_the_original_records() {
    assert!(native_claim_identity_complete("claim", "uid", "rv", Some("box")));
    assert!(native_claim_identity_complete("claim", "uid", "rv", None));
    assert!(!native_claim_identity_complete("", "uid", "rv", None));
    assert!(!native_claim_identity_complete("claim", "", "rv", None));
    assert!(!native_claim_identity_complete("claim", "uid", "", None));
    assert!(!native_claim_identity_complete("claim", "uid", "rv", Some("")));
    assert!(native_cleanup_recorded::<u8>(false, None));
    assert!(native_cleanup_recorded(true, Some(&7)));
    assert!(!native_cleanup_recorded::<u8>(true, None));
}

#[test]
fn native_home_validation_preserves_scope_and_cleanup() {
    let invalid = Err(cma_sandbox_domain::SandboxModelError::InvalidValue {
        field: "sandbox.home",
    });
    assert_eq!(validate_home_sandbox("box", "box"), Ok(()));
    assert_eq!(validate_home_sandbox("box", "other"), invalid);
    assert_eq!(validate_native_home_storage(false, false, None, None), Ok(()));
    assert_eq!(validate_native_home_storage(true, false, None, None), invalid);
    assert_eq!(validate_native_home_storage(true, true, None, None), Ok(()));
    assert_eq!(
        validate_native_home_storage(false, false, Some(b"box"), Some(b"home-box")),
        Ok(())
    );
    assert_eq!(
        validate_native_home_storage(false, false, Some(b"box"), Some(b"home-other")),
        invalid
    );
    assert_eq!(
        validate_native_home_storage(false, false, None, Some(b"home-box")),
        invalid
    );
}

#[test]
fn attachment_requires_an_unreleased_home_and_a_retained_receipt() {
    let request = String::from("retained request");
    let receipt = String::from("retained receipt");
    let selected = retained_home_attachment(false, &request, Some(&receipt)).unwrap();
    assert!(std::ptr::eq(selected.0, &request));
    assert!(std::ptr::eq(selected.1, &receipt));
    assert_eq!(retained_home_attachment(true, &request, Some(&receipt)), None);
    assert_eq!(retained_home_attachment::<_, String>(false, &request, None), None);
}

#[test]
fn native_claim_custody_uses_the_original_storage_identity() {
    assert!(native_claim_visible(false, None));
    assert!(!native_claim_visible(true, None));
    for (cleaned, cleanup_started, expected) in [
        (false, false, true),
        (false, true, false),
        (true, false, false),
        (true, true, false),
    ] {
        assert_eq!(
            native_claim_visible(
                false,
                Some(NativeClaimState {
                    cleaned,
                    cleanup_started
                })
            ),
            expected
        );
    }

    let recorded = || NativeClaimIdentity {
        uid: "uid-1",
        name: "claim-1",
        sandbox_name: Some("box"),
    };
    for (name, uid, sandbox_name, expected) in [
        ("claim-1", "uid-1", Some("box"), true),
        ("claim-2", "uid-1", Some("box"), false),
        ("claim-1", "uid-2", Some("box"), false),
        ("claim-1", "uid-1", Some("replacement"), false),
        ("claim-1", "uid-1", None, false),
    ] {
        assert_eq!(
            cleanup_claim_matches(
                Some(recorded()),
                Some(NativeClaimIdentity {
                    name,
                    uid,
                    sandbox_name
                }),
            ),
            expected
        );
    }
    assert!(!cleanup_claim_matches(Some(recorded()), None));
    assert!(cleanup_claim_matches(None, None));
    assert!(cleanup_claim_matches(
        Some(NativeClaimIdentity {
            sandbox_name: None,
            ..recorded()
        }),
        Some(recorded())
    ));

    for (name, reference, expected) in [
        (Some("box"), "home-box", true),
        (Some("box"), "home-bOx", false),
        (Some("box"), "archive-box", false),
        (Some("box"), "home-box-extra", false),
        (Some(""), "home-", true),
        (None, "home-", false),
        (Some("é"), "home-é", true),
        (Some("é"), "home-e", false),
    ] {
        assert_eq!(
            home_storage_reference_matches(name.map(str::as_bytes), reference.as_bytes()),
            expected,
            "{name:?} {reference}"
        );
    }
}
