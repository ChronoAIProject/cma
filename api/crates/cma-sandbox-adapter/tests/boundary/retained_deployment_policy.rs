use cma_sandbox_adapter::retained_deployment_policy::*;

#[test]
fn retained_route_and_upgrade_keep_exact_observations() {
    assert_eq!(retained_request_route(None, "4", "4", None, "stored"), RetainedRoute::ObserveDigest);
    assert_eq!(retained_request_route(None, "4", "4", Some("other"), "stored"), RetainedRoute::Historical);
    assert_eq!(retained_request_route(Some("4"), "4", "4", Some("other"), "stored"), RetainedRoute::Refused);
    assert_eq!(retained_request_route(Some("3"), "3", "4", Some("stored"), "stored"), RetainedRoute::Exact);
    let home = "a".repeat(43);
    assert!(retained_upgrade_ready(1, 2, 1, Some(&home), Some("1"), Some("1")));
    assert!(!retained_upgrade_ready(1, 1, 1, Some(&home), Some("1"), Some("1")));
    assert!(!retained_upgrade_ready(1, 2, 1, Some(&home), Some("1"), Some("2")));
    assert!(!retained_upgrade_ready(1, 2, 0, Some(&home), Some("1"), Some("1")));
    assert_eq!(released_image_to_apply(None, Some("release")), Some("release"));
    assert_eq!(released_image_to_apply(Some("recorded"), Some("release")), None);
    assert_eq!(historical_policy_order(), [None, Some("false"), Some("true")]);
}

#[test]
fn retained_journal_flag_requires_original_native_home() {
    assert!(retained_journal_home_allowed(None, None));
    for policy in [Some(false), Some(true)] {
        assert!(!retained_journal_home_allowed(policy, None));
        assert!(!retained_journal_home_allowed(policy, Some((JournalHomeMode::LegacySnapshot, true))));
        for mode in [JournalHomeMode::NativeVctEmptyV1, JournalHomeMode::NativeVctFullHomeV2] {
            assert!(!retained_journal_home_allowed(policy, Some((mode, false))));
            assert!(retained_journal_home_allowed(policy, Some((mode, true))));
        }
    }
}

#[test]
fn retained_policy_requires_the_actual_provider_capability() {
    let original = String::from("original");
    assert_eq!(retained_policy_capability(Some(&original)), Ok(&original));
    assert_eq!(retained_policy_capability::<&str>(None), Err(()));
}
