use cma_sandbox_adapter::sandbox_model_policy::{
    legacy_sandbox_probe_fields, sandbox_conditions_ready, sandbox_pod_owner_matches,
    sandbox_spec_digest_matches,
};
use vstd::prelude::*;

verus! {

pub fn check_optional_spec_digest() {
    proof { reveal_strlit("first"); reveal_strlit("second"); }
    let absent = sandbox_spec_digest_matches(None, None);
    let exact = sandbox_spec_digest_matches(Some("first"), Some("first"));
    let changed = sandbox_spec_digest_matches(Some("first"), Some("second"));
    let missing = sandbox_spec_digest_matches(None, Some("first"));
    let unexpected = sandbox_spec_digest_matches(Some("first"), None);
    assert(absent && exact && !changed && !missing && !unexpected); // checks sandbox_spec_digest_rule with native_sandbox_model::check_optional_spec_digest in native_sandbox_model::native_sandbox_probe_compatibility_requires_the_exact_recreated_spec
}

pub fn check_legacy_probe_fields() {
    let period_only = legacy_sandbox_probe_fields(Some(2), Some(1), true, Some(5));
    let timeout_only = legacy_sandbox_probe_fields(Some(1), Some(1), false, Some(5));
    let both = legacy_sandbox_probe_fields(Some(2), Some(1), false, Some(5));
    let present_timeout = legacy_sandbox_probe_fields(Some(1), Some(1), true, Some(5));
    let unknown_period = legacy_sandbox_probe_fields(None, Some(1), true, None);
    assert(period_only == Some((true, false)) && timeout_only == Some((false, true)) && both == Some((true, true)) && present_timeout.is_none() && unknown_period.is_none()); // checks legacy_sandbox_probe_fields_rule with native_sandbox_model::check_legacy_probe_fields in native_sandbox_model::native_sandbox_probe_compatibility_requires_the_exact_recreated_spec
}

pub fn check_current_ready_condition() {
    proof { reveal_strlit("Ready"); reveal_strlit("True"); reveal_strlit("False"); }
    let stale = (Some("Ready"), Some("True"), Some(8i64));
    let not_ready = (Some("Ready"), Some("False"), Some(9i64));
    let ready = (Some("Ready"), Some("True"), Some(9i64));
    let rejects_empty = sandbox_conditions_ready(9, &[]);
    let rejects_stale = sandbox_conditions_ready(9, &[stale, not_ready]);
    let rejects_zero = sandbox_conditions_ready(0, &[(Some("Ready"), Some("True"), Some(0))]);
    let ready_first = sandbox_conditions_ready(9, &[ready, stale, not_ready]);
    let ready_last = sandbox_conditions_ready(9, &[stale, not_ready, ready]);
    assert(!rejects_empty && !rejects_stale && !rejects_zero && ready_first && ready_last); // checks sandbox_conditions_ready_rule with native_sandbox_model::check_current_ready_condition in native_sandbox_model::sandbox_ready_requires_a_current_ready_condition
}

pub fn check_current_pod_owner() {
    proof {
        reveal_strlit("agents.x-k8s.io/v1beta1");
        reveal_strlit("Sandbox");
        reveal_strlit("fixture");
        reveal_strlit("current");
        reveal_strlit("old");
        reveal_strlit("tracking");
    }
    let expected = ("fixture", "fixture", "tracking", "fixture", "current");
    let labels = (Some("fixture"), Some("fixture"), Some("tracking"));
    let stale = ("agents.x-k8s.io/v1beta1", "Sandbox", "fixture", "old", Some(true));
    let current = ("agents.x-k8s.io/v1beta1", "Sandbox", "fixture", "current", Some(true));
    let wrong_uid = sandbox_pod_owner_matches(expected, labels, &[stale]);
    let right_first = sandbox_pod_owner_matches(expected, labels, &[current, stale]);
    let right_last = sandbox_pod_owner_matches(expected, labels, &[stale, current]);
    let wrong_tracking = sandbox_pod_owner_matches(
        expected,
        (Some("fixture"), Some("fixture"), None),
        &[current],
    );
    assert(!wrong_uid && !wrong_tracking && right_first && right_last); // checks sandbox_pod_owner_rule with native_sandbox_model::check_current_pod_owner in native_sandbox_model::sandbox_ownership_checks_the_full_controller_reference
}

}
