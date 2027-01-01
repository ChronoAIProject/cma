use cma_sandbox_adapter::runtime_proof_policy::*;
use vstd::prelude::*;

verus! {

pub fn wrong_request_refuses_before_requesting_home() {
    proof { reveal_strlit("request"); reveal_strlit("home"); reveal_strlit("other"); }
    let wrong = native_runtime_identities("request", "other", "home", None);
    let pending = native_runtime_identities("request", "request", "home", None);
    let exact = native_runtime_identities("request", "request", "home", Some("home"));
    let wrong_home = native_runtime_identities("request", "request", "home", Some("other"));
    assert(wrong == Some(false) && pending == None && exact == Some(true) && wrong_home == Some(false)); // checks native_runtime_identities_rule with native_runtime_proof::wrong_request_refuses_before_requesting_home in native_runtime_proof::runtime_proof_keeps_home_before_pod_and_request_before_home_identity
}

pub fn prepared_or_native_status_requires_an_assignment() {
    let ordinary = native_status_requires_assignment(false, false);
    let prepared = native_status_requires_assignment(true, false);
    let native = native_status_requires_assignment(false, true);
    let both = native_status_requires_assignment(true, true);
    assert(!ordinary && prepared && native && both); // checks native_status_requires_assignment_rule with native_runtime_proof::prepared_or_native_status_requires_an_assignment in native_runtime_proof::native_status_routes_both_wire_frames_and_preserves_scope
}

pub fn request_ownership_precedes_status_read_admission() {
    let wrong_status = native_status_admission(false, true);
    let wrong_other = native_status_admission(false, false);
    let status = native_status_admission(true, true);
    let other = native_status_admission(true, false);
    assert(wrong_status is InvalidPlan && wrong_other is InvalidPlan && status is RequiresAdmittedReads && other is Exchange); // checks native_status_admission_rule with native_runtime_proof::request_ownership_precedes_status_read_admission in native_runtime_proof::native_status_routes_both_wire_frames_and_preserves_scope
}

pub fn status_requires_the_acknowledged_sandbox_generation_and_home() {
    proof { reveal_strlit("sandbox"); reveal_strlit("other"); reveal_strlit("home"); }
    let requested = ("sandbox", 7, "home");
    let exact = native_status_scope(requested, ("sandbox", 7, Some("home")));
    let sandbox = native_status_scope(requested, ("other", 7, Some("home")));
    let generation = native_status_scope(requested, ("sandbox", 8, Some("home")));
    let changed_home = native_status_scope(requested, ("sandbox", 7, Some("other")));
    let missing_home = native_status_scope(requested, ("sandbox", 7, None));
    assert(exact && !sandbox && !generation && !changed_home && !missing_home); // checks native_status_scope_rule with native_runtime_proof::status_requires_the_acknowledged_sandbox_generation_and_home in native_runtime_proof::native_status_scope_uses_exact_acknowledged_values
}

pub fn status_reply_requires_both_fresh_bindings() {
    let exact = native_status_reply(true, Some(true));
    let pod = native_status_reply(false, Some(true));
    let changed_assignment = native_status_reply(true, Some(false));
    let missing_assignment = native_status_reply(true, None);
    assert(exact && !pod && !changed_assignment && !missing_assignment); // checks native_status_reply_rule with native_runtime_proof::status_reply_requires_both_fresh_bindings in native_runtime_proof::native_status_reply_checks_pod_before_assignment
}

pub fn native_runtime_keeps_the_exact_native_scope() {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let same = native_runtime_home_scope(true, Some("one"), "one");
    let wrong = native_runtime_home_scope(true, Some("two"), "one");
    let absent = native_runtime_home_scope(true, None, "one");
    let legacy = native_runtime_home_scope(false, Some("one"), "one");
    assert(same && !wrong && !absent && !legacy); // checks native_runtime_home_scope_rule with native_runtime_proof::native_runtime_keeps_the_exact_native_scope in native_runtime_proof::native_runtime_decisions_retain_scope_name_uid_and_template
}

pub fn native_runtime_requires_the_assigned_name_and_uid() {
    proof { reveal_strlit("name"); reveal_strlit("changed"); reveal_strlit("uid"); }
    let exact = native_runtime_origin_matches(Some("name"), "uid", "name", "uid");
    let missing = native_runtime_origin_matches(None, "uid", "name", "uid");
    let name = native_runtime_origin_matches(Some("changed"), "uid", "name", "uid");
    let uid = native_runtime_origin_matches(Some("name"), "changed", "name", "uid");
    assert(exact && !missing && !name && !uid); // checks native_runtime_origin_matches_rule with native_runtime_proof::native_runtime_requires_the_assigned_name_and_uid in native_runtime_proof::native_runtime_decisions_retain_scope_name_uid_and_template
}

pub fn native_runtime_only_a_retained_upgrade_supersedes_template_failure() {
    let accepted = native_runtime_template(true, Err(4u8));
    let failed = native_runtime_template(false, Err(4u8));
    let accepted_template = native_runtime_template(false, Ok::<(), u8>(()));
    assert(accepted == Ok(()) && failed == Err(4u8) && accepted_template == Ok(())); // checks native_runtime_template_rule with native_runtime_proof::native_runtime_only_a_retained_upgrade_supersedes_template_failure in native_runtime_proof::native_runtime_decisions_retain_scope_name_uid_and_template
}

pub fn native_runtime_requires_identity_equality() {
    proof { reveal_strlit("same"); reveal_strlit("other"); }
    let exact = native_runtime_proof_identity("same", "same");
    let other = native_runtime_proof_identity("same", "other");
    assert(exact && !other); // checks native_runtime_proof_identity_rule with native_runtime_proof::native_runtime_requires_identity_equality in native_runtime_proof::runtime_proof_keeps_home_before_pod_and_request_before_home_identity
}

}
