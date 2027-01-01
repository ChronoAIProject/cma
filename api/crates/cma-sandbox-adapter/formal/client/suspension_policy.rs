use cma_sandbox_adapter::suspension_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_permit_identity() {
    proof { reveal_strlit("runtime"); reveal_strlit("other"); reveal_strlit("uid"); reveal_strlit("foreign"); reveal_strlit("7"); reveal_strlit(""); }
    let exact = permit_identity_matches("runtime", "runtime", "uid", "uid", 2, "7", true);
    let wrong_handle = permit_identity_matches("runtime", "other", "uid", "uid", 2, "7", true);
    let wrong_uid = permit_identity_matches("runtime", "runtime", "uid", "foreign", 2, "7", true);
    let zero_generation = permit_identity_matches("runtime", "runtime", "uid", "uid", 0, "7", true);
    let empty_version = permit_identity_matches("runtime", "runtime", "uid", "uid", 2, "", true);
    let invalid_operation = permit_identity_matches("runtime", "runtime", "uid", "uid", 2, "7", false);
    assert(exact && !wrong_handle && !wrong_uid && !zero_generation && !empty_version && !invalid_operation); // checks suspend_permit_identity_matches_rule with suspension_policy::checks_permit_identity in native_suspend_handoff::transition_permit_identity_requires_the_original_fields
}

pub fn checks_transition_version() {
    proof { reveal_strlit(""); reveal_strlit("7"); reveal_strlit("8"); }
    let absent = transition_version_route(None, Some("7"));
    let empty = transition_version_route(Some(""), Some("7"));
    let stale = transition_version_route(Some("8"), Some("7"));
    let exact = transition_version_route(Some("7"), Some("7"));
    let unpermitted = transition_version_route(Some("8"), None);
    let ghost exact_version = match exact {
        TransitionVersion::Current(version) => version@ == "7"@,
        _ => false,
    };
    let ghost unpermitted_version = match unpermitted {
        TransitionVersion::Current(version) => version@ == "8"@,
        _ => false,
    };
    assert(absent is Missing && empty is Missing && stale is Changed && exact_version && unpermitted_version); // checks suspend_transition_version_route_rule with suspension_policy::checks_transition_version in native_suspend_handoff::transition_version_retains_the_original_version_and_refusal_order
}

pub fn checks_successor() {
    let newer = successor_matches(2, 3, 1, true);
    let same = successor_matches(2, 2, 1, true);
    let older = successor_matches(2, 1, 1, true);
    let no_volume = successor_matches(2, 3, 0, true);
    let new_request = successor_matches(2, 3, 1, false);
    assert(newer && !same && !older && !no_volume && !new_request); // checks suspend_successor_matches_rule with suspension_policy::checks_successor in native_suspend_handoff::successor_must_advance_generation_and_keep_the_original_shape
}

pub fn checks_suspension_recheck() {
    let no_member = must_recheck_suspension(false, 0);
    let last = must_recheck_suspension(true, 4_999_999_999);
    let equal = must_recheck_suspension(true, 5_000_000_000);
    let later = must_recheck_suspension(true, 5_000_000_001);
    assert(no_member && !last && equal && later); // checks must_recheck_suspension_rule with suspension_policy::checks_suspension_recheck in native_suspend_handoff::suspension_recheck_starts_at_five_seconds
}

pub fn checks_suspension_owner() {
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let original = suspension_owner_matches("original", "original");
    let replaced = suspension_owner_matches("replacement", "original");
    assert(original && !replaced); // checks suspension_owner_matches_rule with suspension_policy::checks_suspension_owner in native_suspend_handoff::suspension_matches_only_the_original_owner_uid
}

pub fn checks_suspension_completion() {
    let owned = suspension_poll_action(true, true, true, true);
    let fresh_absent = suspension_poll_action(false, true, false, false);
    let reread_foreign_pod = suspension_poll_action(false, true, true, true);
    let cached_foreign_pod = suspension_poll_action(false, true, false, true);
    let cached_absent = suspension_poll_action(false, false, false, false);
    assert(owned is Wait && fresh_absent is Complete && reread_foreign_pod is Complete && cached_foreign_pod is ConfirmMember && cached_absent is ConfirmMember); // checks suspension_poll_action_rule with suspension_policy::checks_suspension_completion in native_suspend_handoff::suspension_completion_requires_fresh_member_evidence
}

pub fn checks_prepared_conflict() {
    let conflict = prepared_suspend_conflict(Some(409));
    let forbidden = prepared_suspend_conflict(Some(403));
    let precondition = prepared_suspend_conflict(Some(412));
    let unknown = prepared_suspend_conflict(None);
    assert(conflict && !forbidden && !precondition && !unknown); // checks prepared_suspend_conflict_rule with suspension_policy::checks_prepared_conflict in native_suspend_handoff::prepared_suspension_retries_only_conflict
}

pub fn checks_suspension_patch_uid() {
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let original = suspension_patch_uid_matches(Some("original"), Some("original"));
    let replacement = suspension_patch_uid_matches(Some("replacement"), Some("original"));
    let missing = suspension_patch_uid_matches(None, Some("original"));
    let absent = suspension_patch_uid_matches(None, None);
    assert(original && !replacement && !missing && absent); // checks suspension_patch_uid_matches_rule with suspension_policy::checks_suspension_patch_uid in native_suspend_handoff::suspension_patch_requires_the_same_optional_uid
}

pub fn checks_suspend_observed_mode() {
    proof { reveal_strlit("Running"); reveal_strlit("Suspended"); reveal_strlit("Unknown"); }
    let running = suspend_observed_mode(Some("Running"));
    let suspended = suspend_observed_mode(Some("Suspended"));
    let unsupported = suspend_observed_mode(Some("Unknown"));
    let missing = suspend_observed_mode(None);
    assert(running is Running && suspended is Suspended && unsupported is Unsupported && missing is Unsupported); // checks suspend_observed_mode_rule with suspension_policy::checks_suspend_observed_mode in native_suspend_handoff::suspend_mode_requires_a_running_or_suspended_member
}

}
