use cma_sandbox_adapter::native_runtime_upgrade_policy::*;
use RuntimeUpgradeRequestCheck::*;

#[test]
fn native_upgrade_member_readback_checks_same_generation_evidence() {
    let retained = ("member", 2, "image", "request");
    assert!(runtime_upgrade_readback_matches(
        (Some("member"), 2, Some("image"), Some("request")),
        retained,
    ));
    assert!(runtime_upgrade_readback_matches(
        (Some("member"), 3, Some("image"), None),
        retained,
    ));
    for changed in [
        (None, 2, Some("image"), Some("request")),
        (Some("other"), 3, Some("image"), Some("request")),
        (Some("member"), 1, Some("image"), Some("request")),
        (Some("member"), 2, Some("image"), None),
        (Some("member"), 2, Some("image"), Some("other")),
        (Some("member"), 3, Some("other"), None),
    ] {
        assert!(!runtime_upgrade_readback_matches(changed, retained));
    }
}

#[test]
fn native_upgrade_request_check_preserves_historical_policy_and_digest_precedence() {
    assert!(matches!(
        runtime_upgrade_request_check(("image", 2, "4", None), ("image", 2, 1, None), "4"),
        CompareOriginalRequest,
    ));
    assert!(matches!(
        runtime_upgrade_request_check(("image", 3, "4", None), ("image", 2, 1, None), "4"),
        AcceptLaterGeneration,
    ));
    for observed in [("foreign", 3, "4", None), ("image", 1, "4", None)] {
        assert!(matches!(
            runtime_upgrade_request_check(observed, ("image", 2, 1, None), "4"),
            Refuse
        ));
    }
    for (journal, enabled) in [("true", true), ("false", false)] {
        let retained = ("image", 2, 2, Some(enabled));
        assert!(matches!(
            runtime_upgrade_request_check(("image", 2, "3", Some(journal)), retained, "4"),
            CompareOriginalRequest,
        ));
        assert!(matches!(
            runtime_upgrade_request_check(("image", 3, "3", None), retained, "4"),
            Refuse
        ));
        assert!(matches!(
            runtime_upgrade_request_check(("image", 3, "4", Some(journal)), retained, "4"),
            Refuse
        ));
    }
    let retained = ("image", 2, 3, Some(true));
    assert!(matches!(
        runtime_upgrade_request_check(("image", 2, "4", None), retained, "4"),
        CompareOriginalRequest
    ));
    assert!(matches!(
        runtime_upgrade_request_check(("image", 3, "4", Some("true")), retained, "4"),
        Refuse
    ));
    assert!(matches!(
        runtime_upgrade_request_check(("image", 3, "3", None), retained, "4"),
        Refuse
    ));
    assert!(matches!(
        runtime_upgrade_request_check(("image", 3, "4", None), ("image", 2, 4, Some(true)), "4"),
        Refuse
    ));
}

#[test]
fn native_upgrade_lineage_requires_the_original_home_and_predecessor() {
    for (version, predecessor, native_home, expected) in [
        (1, None, true, true),
        (1, Some("9"), true, false),
        (2, None, true, false),
        (2, Some("9"), true, true),
        (3, Some("9"), false, false),
        (3, Some(""), true, false),
        (4, Some("9"), true, false),
    ] {
        assert_eq!(
            runtime_upgrade_envelope_matches(version, predecessor, native_home),
            expected
        );
    }

    let origin = ("origin", "origin");
    let generations = (1, 1, 2);
    let digests = (true, true);
    let initial = (None, "original", "original");
    assert!(runtime_upgrade_lineage_matches(
        origin,
        generations,
        digests,
        initial
    ));
    assert!(!runtime_upgrade_lineage_matches(
        ("other", "origin"),
        generations,
        digests,
        initial
    ));
    assert!(!runtime_upgrade_lineage_matches(
        origin,
        (1, 0, 2),
        digests,
        initial
    ));
    assert!(!runtime_upgrade_lineage_matches(
        origin,
        (1, 2, 2),
        digests,
        initial
    ));
    assert!(!runtime_upgrade_lineage_matches(
        origin,
        generations,
        (false, true),
        initial
    ));
    assert!(!runtime_upgrade_lineage_matches(
        origin,
        generations,
        (true, false),
        initial
    ));
    for (prior, allowed) in [(None, false), (Some(false), false), (Some(true), true)] {
        assert_eq!(
            runtime_upgrade_lineage_matches(
                origin,
                generations,
                digests,
                (prior, "changed", "original")
            ),
            allowed,
        );
    }
}

#[test]
fn native_upgrade_shape_limits_are_measured_in_bytes() {
    assert!(!runtime_upgrade_operation_fits(b""));
    assert!(runtime_upgrade_operation_fits("é".repeat(64).as_bytes()));
    assert!(!runtime_upgrade_operation_fits("é".repeat(65).as_bytes()));
    assert!(runtime_upgrade_annotation_fits(&[0; 8192]));
    assert!(!runtime_upgrade_annotation_fits(&[0; 8193]));
}

#[test]
fn stopped_runtime_still_requires_the_original_request() {
    let retained = ("original", 5);
    assert!(stopped_historical_request_matches(
        ("3", "original", 5),
        retained
    ));
    assert!(stopped_historical_request_matches(
        ("3", "original", 6),
        retained
    ));
    for refused in [
        ("4", "original", 5),
        ("3", "other", 5),
        ("3", "original", 4),
    ] {
        assert!(!stopped_historical_request_matches(refused, retained));
    }

    let retained = ("fingerprint", "member");
    assert!(stopped_historical_evidence_matches(
        ("fingerprint", Some("member")),
        retained
    ));
    for refused in [
        ("fingerprint", None),
        ("other", Some("member")),
        ("fingerprint", Some("other")),
    ] {
        assert!(!stopped_historical_evidence_matches(refused, retained));
    }
}

#[test]
fn retired_policy_refuses_legacy_home_or_an_external_template() {
    for native_home in [false, true] {
        for static_network in [false, true] {
            assert_eq!(
                retired_policy_candidate(native_home, static_network, false),
                native_home
            );
            assert_eq!(
                retired_policy_candidate(native_home, static_network, true),
                native_home && static_network
            );
        }
    }
}
