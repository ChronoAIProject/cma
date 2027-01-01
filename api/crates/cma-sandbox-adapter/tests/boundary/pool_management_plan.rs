use cma_sandbox_adapter::management_plan_policy::*;

#[test]
fn configuration_requires_scope_and_rebuilt_plan() {
    let scope = ("ns", "deploy");
    assert!(pool_plan_scope_matches(scope, scope));
    assert!(!pool_plan_scope_matches(("other", "deploy"), scope));
    assert!(!pool_plan_scope_matches(("ns", "other"), scope));
    assert!(pool_plan_authority_matches(true, Some(true)));
    assert!(!pool_plan_authority_matches(false, Some(true)));
    assert!(!pool_plan_authority_matches(true, Some(false)));
    assert!(!pool_plan_authority_matches(true, None));
}

#[test]
fn cold_pool_authority_retains_both_checks_and_template_identity() {
    let uid = Some("template-uid");
    assert!(pool_cold_authority_matches(true, true, uid, "template-uid"));
    assert!(!pool_cold_authority_matches(
        false,
        true,
        uid,
        "template-uid"
    ));
    assert!(!pool_cold_authority_matches(
        true,
        false,
        uid,
        "template-uid"
    ));
    assert!(!pool_cold_authority_matches(true, true, uid, "other"));
    assert!(!pool_cold_authority_matches(true, true, None, "other"));
    assert!(pool_cold_authority_matches(true, true, None, ""));
}

#[test]
fn retained_pool_binding_checks_each_identity_field() {
    let expected = ("digest", "template", "pool");
    let uids = ("template-uid", "pool-uid");
    assert!(pool_retained_binding_matches(expected, expected, uids));
    for retained in [
        ("different", "template", "pool"),
        ("digest", "different", "pool"),
        ("digest", "template", "different"),
    ] {
        assert!(!pool_retained_binding_matches(retained, expected, uids));
    }
    for uids in [("", "pool-uid"), ("template-uid", "")] {
        assert!(!pool_retained_binding_matches(expected, expected, uids));
    }
}
