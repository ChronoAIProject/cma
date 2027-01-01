use cma_sandbox_adapter::native_context_policy::*;

#[test]
fn context_checks_fresh_runtime_and_publication() {
    assert_eq!(native_context_state(true, Some("Suspended"), true), "terminating");
    assert_eq!(native_context_state(false, Some("Suspended"), true), "suspended");
    assert_eq!(native_context_state(false, None, true), "running");
    assert_eq!(native_context_state(false, None, false), "pending");
    assert_eq!(native_context_refresh_delay(1, 29_999_999_999), Some(250));
    assert_eq!(native_context_refresh_delay(1, 30_000_000_000), Some(500));
    assert_eq!(native_context_refresh_delay(2, 0), None);
    assert!(native_context_hydration_matches(true, true, Some("container"), Some(0)));
    assert!(!native_context_hydration_matches(false, true, Some("container"), Some(0)));
    assert!(!native_context_hydration_matches(true, false, Some("container"), Some(0)));
    assert!(!native_context_hydration_matches(true, true, None, Some(0)));
    assert!(!native_context_hydration_matches(true, true, Some("container"), Some(-1)));
    use NativeContextPublication::*;
    assert_eq!(native_context_publication(Some((true, true)), false, 2, 2), Reuse);
    assert_eq!(native_context_publication(Some((true, false)), false, 2, 2), Changed);
    assert_eq!(native_context_publication(Some((false, true)), false, 2, 2), Changed);
    assert_eq!(native_context_publication(Some((false, false)), true, 2, 2), Publish);
    assert_eq!(native_context_publication(None, true, 2, 2), EvictAndPublish);
    assert_eq!(native_context_publication(None, false, 2, 2), Changed);
}
