use cma_auth::credit_hint_rules::{credit_hint_episode, credit_hint_revision};

#[test]
fn standing_hint_keeps_only_the_configured_service_and_positive_canonical_revision() {
    let service = "sandbox-billing";
    let largest_owner = "é".repeat(64);
    let oversized_owner = "é".repeat(65);
    assert_eq!(
        credit_hint_revision(service, service, largest_owner.as_bytes(), i64::MAX, None),
        Some(i64::MAX as u64),
    );
    assert_eq!(
        credit_hint_revision(service, service, b"payer", 1, Some(("1", "1"))),
        Some(1),
    );
    for (actual_service, owner, revision, spelling) in [
        ("Sandbox-billing", "payer", 1, None),
        (service, "", 1, None),
        (service, oversized_owner.as_str(), 1, None),
        (service, "payer", 0, None),
        (service, "payer", -1, Some(("-1", "-1"))),
        (service, "payer", 1, Some(("01", "1"))),
    ] {
        assert_eq!(
            credit_hint_revision(
                actual_service,
                service,
                owner.as_bytes(),
                revision,
                spelling
            ),
            None,
        );
    }
}

#[test]
fn advisory_episode_keeps_exactly_the_canonical_in_range_revision() {
    assert_eq!(credit_hint_episode(6, 1, "1", "1"), Some(1));
    assert_eq!(credit_hint_episode(6, 6, "6", "6"), Some(6));
    assert_eq!(credit_hint_episode(6, 0, "0", "0"), None);
    assert_eq!(credit_hint_episode(6, 7, "7", "7"), None);
    assert_eq!(credit_hint_episode(6, 6, "+6", "6"), None);
}
