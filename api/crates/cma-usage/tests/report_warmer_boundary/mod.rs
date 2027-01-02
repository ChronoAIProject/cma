use cma_usage::report_warmer_rules::*;

#[test]
fn warmer_keeps_both_config_switches_and_original_control_lease() {
    assert!(warm_schedule(false, true, 300).is_none());
    assert!(warm_schedule(true, false, 300).is_none());
    let plan = warm_schedule(true, true, 300).unwrap();
    assert_eq!(
        (
            plan.interval_seconds,
            plan.deadline_seconds,
            plan.lease_seconds
        ),
        (300, 45, 70)
    );
    assert_eq!(
        (
            plan.key,
            plan.schema_version,
            plan.initial_expiry,
            plan.initial_holder,
            plan.holder_prefix
        ),
        ("view-warmer", 1, 0, "", "usage-warmer-")
    );
}

#[test]
fn warmer_requires_configured_owner_for_the_exact_named_canary() {
    let plan = warm_scope_plan("configured-owner", true, Some("test-sandbox"));
    assert_eq!(
        (plan.principal, plan.admin, plan.requested_id),
        ("configured-owner", true, Some("test-sandbox"))
    );
    let check = plan.canary.unwrap();
    assert_eq!(
        (check.principal, check.sandbox_id, check.admin),
        ("configured-owner", "test-sandbox", false)
    );
    let entire = warm_scope_plan("configured-owner", true, None);
    assert!(entire.canary.is_none());
    assert!(entire.admin);
}

#[test]
fn warmer_log_distinguishes_refusal_and_timeout_from_success() {
    assert!(warm_success::<_, &str>(Ok(Ok::<_, &str>(()))));
    assert!(!warm_success::<_, &str>(Ok(Err("unavailable"))));
    assert!(!warm_success::<&str, _>(Err("elapsed")));
}
