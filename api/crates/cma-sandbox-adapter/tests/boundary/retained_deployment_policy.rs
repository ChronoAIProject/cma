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
