use cma_sandbox_adapter::hosted_context_goal_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_context_goal_update_kind() {
    let exact = context_goal_update_kind(Some("session_info_update"));
    assert(exact); // checks context_goal_update_kind_rule with context_goal_policy::check_context_goal_update_kind in context_goal_policy::context_goal_obeys_exact_session_and_sticky_safety
    let absent = context_goal_update_kind(None);
    assert(!absent);
    assert("usage_update"@ != "session_info_update"@) by(compute);
    let unrelated = context_goal_update_kind(Some("usage_update"));
    assert(!unrelated);
}

pub fn check_context_goal_safe() {
    let owner = context_goal_safe(ContextGoalState { session: Some("s"), safe: true }, "s");
    assert(owner); // checks context_goal_safe_rule with context_goal_policy::check_context_goal_safe in context_goal_policy::context_goal_obeys_exact_session_and_sticky_safety
    let missing = context_goal_safe(ContextGoalState { session: None, safe: true }, "s");
    assert(!missing);
    assert("s"@ != "foreign"@) by(compute);
    let foreign = context_goal_safe(ContextGoalState { session: Some("s"), safe: true }, "foreign");
    assert(!foreign);
}

pub fn check_context_goal_update() {
    let first = context_goal_update(None, "s", true);
    assert(first == Some(true));
    let veto = context_goal_update(Some(ContextGoalState { session: Some("s"), safe: false }), "s", true);
    assert(veto == Some(false)); // checks context_goal_update_rule with context_goal_policy::check_context_goal_update in context_goal_policy::context_goal_obeys_exact_session_and_sticky_safety
    let unnamed = context_goal_update(Some(ContextGoalState { session: None, safe: true }), "s", true);
    assert(unnamed is None);
    assert("foreign"@ != "s"@) by(compute);
    let unrelated = context_goal_update(Some(ContextGoalState { session: Some("foreign"), safe: true }), "s", false);
    assert(unrelated is None);
}

pub fn check_context_readiness() {
    let local = context_readiness(Some(true), false);
    let permitted = context_readiness(None, true);
    let disabled = context_readiness(None, false);
    let unsafe_goal = context_readiness(Some(false), true);
    assert(local is Confirmed && permitted is InspectTransport && disabled is Refuse && unsafe_goal is Refuse); // checks context_readiness_rule with context_goal_policy::check_context_readiness in context_goal_policy::context_readiness_inspects_only_an_unobserved_goal
}

pub fn check_context_pending_prompt(rows: &[bool]) {
    let observed = context_pending_prompt(rows);
    let missing = context_pending_prompt(&[false, false]);
    let later = context_pending_prompt(&[false, true]);
    let first = context_pending_prompt(&[true, false]);
    assert(observed == (exists |i: int| 0 <= i < rows@.len() && rows@[i]) && !missing && later && first); // checks context_pending_prompt_rule with context_goal_policy::check_context_pending_prompt in context_goal_policy::pending_prompt_considers_every_pending_call
}

pub fn check_context_busy_observations(waiters: usize, orphaned: Option<bool>, blocked: Option<bool>, pending: Option<bool>) {
    let actual = context_busy_observations(waiters, orphaned, blocked, pending);
    let empty = context_busy_observations(0, Some(false), Some(false), Some(false));
    let owned = context_busy_observations(1, None, None, None);
    let orphan = context_busy_observations(0, Some(true), None, None);
    let permission = context_busy_observations(0, Some(false), Some(true), None);
    let prompt = context_busy_observations(0, Some(false), Some(false), Some(true));
    assert(actual == (waiters != 0 || orphaned == Some(true) || blocked == Some(true) || pending == Some(true)) && !empty && owned && orphan && permission && prompt); // checks context_busy_observations_rule with context_goal_policy::check_context_busy_observations in context_goal_policy::busy_considers_every_observed_source
}

pub fn check_context_receipt_gate(sequence: u64, busy: Option<bool>) {
    let actual = context_receipt_allowed(sequence, busy);
    let zero = context_receipt_allowed(0, Some(false));
    let unknown = context_receipt_allowed(1, None);
    let occupied = context_receipt_allowed(1, Some(true));
    let idle = context_receipt_allowed(1, Some(false));
    assert(actual == (sequence > 0 && busy == Some(false)) && !zero && !unknown && !occupied && idle); // checks context_receipt_gate_rule with context_goal_policy::check_context_receipt_gate in context_goal_policy::receipt_requires_positive_sequence_and_observed_idle
}

pub fn check_context_local_ready(busy: bool, safe: Option<bool>) {
    let actual = context_local_ready(busy, safe);
    let unknown = context_local_ready(false, None);
    let unsafe_goal = context_local_ready(false, Some(false));
    let occupied = context_local_ready(true, Some(true));
    let ready = context_local_ready(false, Some(true));
    assert(actual == (!busy && safe == Some(true)) && !unknown && !unsafe_goal && !occupied && ready); // checks context_local_ready_rule with context_goal_policy::check_context_local_ready in context_goal_policy::local_readiness_requires_confirmed_safe_idle_goal
}

pub fn check_context_refresh_admitted(busy: bool, safe: Option<bool>) {
    let actual = context_refresh_admitted(busy, safe);
    let unknown = context_refresh_admitted(false, None);
    let unsafe_goal = context_refresh_admitted(false, Some(false));
    let occupied = context_refresh_admitted(true, Some(true));
    let ready = context_refresh_admitted(false, Some(true));
    assert(actual == (!busy && safe != Some(false)) && unknown && !unsafe_goal && !occupied && ready); // checks context_refresh_admitted_rule with context_goal_policy::check_context_refresh_admitted in context_goal_policy::refresh_keeps_absent_and_unsafe_goal_distinct
}

pub fn refresh_identity(cwd: &[u8], model_bytes: usize) {
    let actual = context_refresh_identity_valid(cwd, model_bytes);
    let relative = context_refresh_identity_valid(&[b'x'],1);
    let null = context_refresh_identity_valid(&[b'/',0],1);
    let no_model = context_refresh_identity_valid(&[b'/'],0);
    let root = context_refresh_identity_valid(&[b'/'],1);
    assert(actual == (0 < cwd@.len() <= 4096 && cwd@[0] == b'/' && model_bytes > 0 && forall |i: int| 0 <= i < cwd@.len() ==> cwd@[i] != 0) && !relative && !null && !no_model && root); // checks context_refresh_identity_rule with context_goal_policy::refresh_identity in context_goal_policy::refresh_identity_has_original_path_and_model_bounds
}

pub fn remote_probe(service: bool, goal_absent: Option<bool>) {
    let actual = context_remote_probe_allowed(service, goal_absent);
    let none = context_remote_probe_allowed(true,None);
    let observed = context_remote_probe_allowed(true,Some(false));
    let unobserved = context_remote_probe_allowed(true,Some(true));
    let no_service = context_remote_probe_allowed(false,Some(true));
    assert(actual == (service && goal_absent == Some(true)) && !none && !observed && unobserved && !no_service); // checks context_remote_probe_rule with context_goal_policy::remote_probe in context_goal_policy::refresh_probe_and_loaded_identity_preserve_original_optional_fields
}

pub fn loaded_session(expected: &str, reported: Option<&str>) {
    let actual = context_loaded_session_matches(expected, reported);
    let absent = context_loaded_session_matches("s",None);
    let exact = context_loaded_session_matches("s",Some("s"));
    proof { reveal_strlit("s"); reveal_strlit("other"); assert("s"@.len() == 1); assert("other"@.len() == 5); }
    let other = context_loaded_session_matches("s",Some("other"));
    assert(actual == (match reported { None => true, Some(session) => session@ == expected@ }) && absent && exact && !other); // checks context_loaded_session_rule with context_goal_policy::loaded_session in context_goal_policy::refresh_probe_and_loaded_identity_preserve_original_optional_fields
}


pub fn check_refresh_refusal(reason: RefreshRefusal) {
    let actual = context_refresh_refusal(reason);
    let busy = context_refresh_refusal(RefreshRefusal::Busy);
    let changed = context_refresh_refusal(RefreshRefusal::ActiveSessionChanged);
    let unknown = context_refresh_refusal(RefreshRefusal::Unconfirmed);
    let ghost original = match reason {
        RefreshRefusal::Busy => actual == RefreshError::Conflict("conversation must settle before managed context refresh"),
        RefreshRefusal::MissingWriter => actual == RefreshError::Unsupported("runtime has no retained context writer"),
        RefreshRefusal::InvalidIdentity => actual == RefreshError::Unsupported("retained context identity is invalid"),
        RefreshRefusal::ReloadBusy => actual == RefreshError::Conflict("conversation became busy before managed context reload"),
        RefreshRefusal::LoadedDifferentSession => actual == RefreshError::Rejected("managed refresh loaded another conversation"),
        RefreshRefusal::ActiveSessionChanged => actual == RefreshError::Rejected("managed refresh changed conversation identity"),
        RefreshRefusal::Unconfirmed => actual == RefreshError::Unavailable("managed context refresh is not confirmed"),
    };
    assert(original && busy == RefreshError::Conflict("conversation must settle before managed context refresh") && changed == RefreshError::Rejected("managed refresh changed conversation identity") && unknown == RefreshError::Unavailable("managed context refresh is not confirmed")); // checks context_refresh_refusal_rule with context_goal_policy::check_refresh_refusal in context_goal_policy::refresh_refusal_preserves_exact_category_and_message
}

}
