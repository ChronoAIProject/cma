use cma_sandbox_domain::home_custody::{
    cleanup_claim_matches, home_storage_reference_matches, native_claim_visible,
    NativeClaimIdentity, NativeClaimState,
};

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
