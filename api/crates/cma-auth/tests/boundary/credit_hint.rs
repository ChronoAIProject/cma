use cma_auth::credit_hint_rules::{
    credit_hint_episode, credit_hint_revision, install_credit_hint_routes,
};

#[test]
fn credit_route_keeps_the_supplied_payload_and_the_guild_setting() {
    for (original, enabled, expected) in [
        (Some("original-guild"), true, Some("original-guild")),
        (Some("original-guild"), false, None),
        (None, true, None),
        (None, false, None),
    ] {
        let mut guild = original;
        let mut credit = Some(("prior-service", "prior-sink"));
        install_credit_hint_routes(
            &mut guild,
            &mut credit,
            ("supplied-service", "supplied-sink"),
            enabled,
        );
        assert_eq!(guild, expected);
        assert_eq!(credit, Some(("supplied-service", "supplied-sink")));
    }
}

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
