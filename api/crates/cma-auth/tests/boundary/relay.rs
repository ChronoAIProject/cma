use cma_auth::rules::{relay_ingress_recent, relay_peer_remaining, relay_target_matches};

#[test]
fn target_requires_the_exact_method_and_digest() {
    let target = [1; 32];
    let other = [2; 32];
    assert!(relay_target_matches(Some(("GET", &target)), "GET", &target));
    assert!(!relay_target_matches(
        Some(("GET", &target)),
        "POST",
        &target
    ));
    assert!(!relay_target_matches(Some(("GET", &target)), "GET", &other));
    assert!(!relay_target_matches(None, "GET", &target));
}

#[test]
fn ingress_and_peer_expiry_keep_their_distinct_edges() {
    assert!(relay_ingress_recent(9, 10));
    assert!(!relay_ingress_recent(10, 10));
    assert_eq!(relay_peer_remaining(None), None);
    assert_eq!(relay_peer_remaining(Some(0)), None);
    assert_eq!(relay_peer_remaining(Some(1)), Some(1));
    assert_eq!(
        relay_peer_remaining(Some(9_000_000_000)),
        Some(9_000_000_000)
    );
    assert_eq!(relay_peer_remaining(Some(9_000_000_001)), None);
    assert_eq!(relay_peer_remaining(Some(u128::MAX)), None);
}

#[test]
fn peer_claim_uses_the_shortest_live_horizon() {
    use cma_auth::rules::relay_peer_claim_horizon;

    assert_eq!(relay_peer_claim_horizon(Some(9), Some(3), Some(5)), Some(3));
    assert_eq!(relay_peer_claim_horizon(Some(3), Some(9), Some(5)), Some(3));
    assert_eq!(relay_peer_claim_horizon(Some(5), Some(9), Some(3)), Some(3));
    assert_eq!(relay_peer_claim_horizon(Some(9), None, Some(5)), None);
    assert_eq!(relay_peer_claim_horizon(Some(9), Some(3), Some(0)), None);
    assert_eq!(
        relay_peer_claim_horizon(Some(u128::MAX), Some(u128::MAX), Some(u128::MAX)),
        Some(9_000_000_000)
    );
}

#[test]
fn reuse_requires_the_exact_current_verification_key() {
    use cma_auth::rules::{relay_verification_key_matches, RelayVerificationKey};

    let original = RelayVerificationKey {
        subject: "person",
        incarnation: "incarnation",
        generation: 2,
        access: &[1; 32],
        expires: Ok(9),
    };
    let candidates = [
        RelayVerificationKey {
            subject: "other",
            ..original
        },
        RelayVerificationKey {
            incarnation: "replacement",
            ..original
        },
        RelayVerificationKey {
            generation: 3,
            ..original
        },
        RelayVerificationKey {
            access: &[2; 32],
            ..original
        },
        RelayVerificationKey {
            expires: Ok(10),
            ..original
        },
        RelayVerificationKey {
            expires: Err(9),
            ..original
        },
    ];
    assert!(relay_verification_key_matches(
        "person", &original, &original
    ));
    assert!(!relay_verification_key_matches(
        "another", &original, &original
    ));
    for candidate in candidates {
        assert!(!relay_verification_key_matches(
            "person", &candidate, &original
        ));
    }
}

#[test]
fn peer_setup_requires_version_one_and_the_retained_cookie() {
    use cma_auth::rules::{relay_peer_digest_matches, relay_peer_version_allowed};

    assert!(relay_peer_version_allowed(1, true));
    assert!(!relay_peer_version_allowed(0, true));
    assert!(!relay_peer_version_allowed(2, true));
    assert!(!relay_peer_version_allowed(1, false));
    let expected = [1; 32];
    let mut other = expected;
    other[31] = 0;
    assert!(relay_peer_digest_matches(&expected, Some(&expected)));
    assert!(!relay_peer_digest_matches(&expected, Some(&other)));
    assert!(!relay_peer_digest_matches(&expected, None));
}

#[test]
fn peer_claim_target_requires_an_exact_get() {
    use cma_auth::rules::relay_peer_target_matches;

    assert!(relay_peer_target_matches(
        Some(("GET", &[1; 32])),
        "GET",
        &[1; 32]
    ));
    assert!(!relay_peer_target_matches(
        Some(("PATCH", &[1; 32])),
        "PATCH",
        &[1; 32]
    ));
    assert!(!relay_peer_target_matches(
        Some(("GET", &[1; 32])),
        "GET",
        &[2; 32]
    ));
    assert!(!relay_peer_target_matches(None, "GET", &[1; 32]));
}

#[test]
fn credential_reuse_requires_the_exact_original_value() {
    use cma_auth::rules::relay_credential_text_matches;

    assert!(relay_credential_text_matches(
        Some("fixture"),
        Some("fixture")
    ));
    assert!(!relay_credential_text_matches(
        Some("fixture"),
        Some("fixture ")
    ));
    assert!(!relay_credential_text_matches(Some("fixture"), None));
    assert!(!relay_credential_text_matches(None, Some("fixture")));
    assert!(relay_credential_text_matches(None, None));
}
