use cma_sandbox_adapter::management_selection::*;

#[test]
fn selection_checks_canary_mode_and_observed_request_identity() {
    for (canary, native, full, allowed) in [
        (false, false, false, true),
        (true, true, true, true),
        (true, false, true, false),
        (true, true, false, false),
    ] {
        assert_eq!(pool_selection_canary_allowed(canary, native, full), allowed);
    }
    assert!(pool_selection_request_matches("sandbox-a", "sandbox-a", 0));
    assert!(!pool_selection_request_matches("sandbox-b", "sandbox-a", 0));
    assert!(!pool_selection_request_matches("sandbox-a", "sandbox-a", 1));
}

#[test]
fn selection_uses_both_policy_matches_and_actual_ready_counts() {
    assert!(pool_selection_matches((true, true), (true, 1, 1)));
    assert!(!pool_selection_matches((false, true), (true, 1, 1)));
    assert!(!pool_selection_matches((true, false), (true, 1, 1)));
    for readiness in [(false, 1, 1), (true, 0, 1), (true, 1, 0)] {
        assert!(!pool_selection_matches((true, true), readiness));
    }
}

#[test]
fn legacy_selection_requires_original_text_and_non_canary_pool() {
    let images = (false, "admitted", "admitted");
    let limits = (Some("750m"), "750m", Some("1536Mi"), "1536Mi");
    assert!(pool_selection_legacy_matches(
        images,
        limits,
        (true, true),
        (true, 1, 1)
    ));
    for candidate in [(true, "admitted", "admitted"), (false, "old", "admitted")] {
        assert!(!pool_selection_legacy_matches(
            candidate,
            limits,
            (true, true),
            (true, 1, 1)
        ));
    }
    for resources in [
        (None, "750m", Some("1536Mi"), "1536Mi"),
        (Some("0750m"), "750m", Some("1536Mi"), "1536Mi"),
        (Some("750m"), "750m", None, "1536Mi"),
        (Some("750m"), "750m", Some("01536Mi"), "1536Mi"),
    ] {
        assert!(!pool_selection_legacy_matches(
            images,
            resources,
            (true, true),
            (true, 1, 1)
        ));
    }
    assert!(!pool_selection_legacy_matches(
        images,
        limits,
        (true, false),
        (true, 1, 1)
    ));
    assert!(!pool_selection_legacy_matches(
        images,
        limits,
        (false, true),
        (true, 1, 1)
    ));
    assert!(!pool_selection_legacy_matches(
        images,
        limits,
        (true, true),
        (true, 0, 1)
    ));
}

#[test]
fn cold_selection_keeps_image_and_reflector_admission() {
    assert!(pool_selection_image_matches("runtime", "runtime"));
    assert!(!pool_selection_image_matches("runtime-other", "runtime"));
    assert!(pool_missing_cold_can_create(false, false));
    assert!(pool_missing_cold_can_create(false, true));
    assert!(pool_missing_cold_can_create(true, true));
    assert!(!pool_missing_cold_can_create(true, false));
}
