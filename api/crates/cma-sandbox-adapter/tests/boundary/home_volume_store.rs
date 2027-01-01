use cma_sandbox_adapter::{
    home_export_job_shape::HomeClaimMode,
    home_volume_store_policy::{
        home_allocation_observation, home_scope_decision, home_template_qualified,
        HomeAllocationObservation, HomeScopeDecision,
    },
};

#[test]
fn direct_scope_requires_legacy_authority() {
    for recorded in [None, Some("current")] {
        assert!(matches!(
            home_scope_decision(HomeClaimMode::LegacySnapshot, recorded, "current"),
            HomeScopeDecision::Direct
        ));
    }
    assert!(matches!(
        home_scope_decision(HomeClaimMode::LegacySnapshot, Some("foreign"), "current"),
        HomeScopeDecision::Foreign
    ));
    for mode in [
        HomeClaimMode::NativeVctEmpty,
        HomeClaimMode::NativeVctFullHome,
    ] {
        assert!(matches!(
            home_scope_decision(mode, Some("foreign"), "current"),
            HomeScopeDecision::Native
        ));
    }
}

#[test]
fn template_requires_every_observed_field() {
    let expected = "original";
    assert!(home_template_qualified(
        expected,
        Some(expected),
        false,
        Some("1"),
        Some(true)
    ));
    for (uid, deleting, marker, ready) in [
        (None, false, Some("1"), Some(true)),
        (Some("replacement"), false, Some("1"), Some(true)),
        (Some(expected), true, Some("1"), Some(true)),
        (Some(expected), false, None, Some(true)),
        (Some(expected), false, Some("2"), Some(true)),
        (Some(expected), false, Some("1"), None),
        (Some(expected), false, Some("1"), Some(false)),
    ] {
        assert!(!home_template_qualified(
            expected, uid, deleting, marker, ready
        ));
    }
}

#[test]
fn ordinary_and_adopted_conflict_without_selection() {
    assert!(matches!(
        home_allocation_observation(None::<String>, None),
        HomeAllocationObservation::Absent
    ));
    assert!(
        matches!(home_allocation_observation(Some(String::from("ordinary")), None), HomeAllocationObservation::Present(row) if row == "ordinary")
    );
    assert!(
        matches!(home_allocation_observation(None, Some(String::from("adopted"))), HomeAllocationObservation::Present(row) if row == "adopted")
    );
    assert!(matches!(
        home_allocation_observation(
            Some(String::from("ordinary")),
            Some(String::from("adopted"))
        ),
        HomeAllocationObservation::Conflicting
    ));
}

#[test]
fn release_requires_the_observed_version_even_before_reread() {
    use cma_sandbox_adapter::home_volume_store_policy::{home_claim_release, HomeClaimRelease};
    for deleting in [false, true] {
        assert!(matches!(
            home_claim_release(None, deleting),
            HomeClaimRelease::MissingVersion
        ));
        assert!(matches!(
            home_claim_release(Some(""), deleting),
            HomeClaimRelease::MissingVersion
        ));
    }
    assert!(matches!(
        home_claim_release(Some("81"), true),
        HomeClaimRelease::Observe
    ));
    assert!(matches!(
        home_claim_release(Some("81"), false),
        HomeClaimRelease::Delete { version: "81" }
    ));
}

#[test]
fn provider_status_preserves_rejection_codes() {
    use cma_sandbox_adapter::home_volume_store_policy::home_provider_rejection_status;
    for status in [400, 401, 403, 422] {
        assert_eq!(home_provider_rejection_status(Some(status)), Some(status));
    }
    for status in [None, Some(404), Some(405), Some(409), Some(429), Some(500)] {
        assert_eq!(home_provider_rejection_status(status), None);
    }
}
