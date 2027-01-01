use cma_sandbox_adapter::native_pool_cleanup_policy::*;
use vstd::prelude::*;

verus! {

pub fn cleanup_keeps_the_first_member_with_the_original_name() {
    proof { reveal_strlit("other"); reveal_strlit("member"); reveal_strlit("missing"); }
    let names: &[&str] = &["other", "member", "member"];
    proof { assert(names@ =~= seq!["other", "member", "member"]); }
    let first = cleanup_first_named_member(names, "member");
    let missing = cleanup_first_named_member(names, "missing");
    assert(first == Some(1) && missing.is_none()); // checks cleanup_first_named_member_rule with native_pool_cleanup::cleanup_keeps_the_first_member_with_the_original_name in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn a_repeated_member_name_never_qualifies() {
    let empty = cleanup_unique_members(0, 0);
    let unique = cleanup_unique_members(3, 3);
    let repeated = cleanup_unique_members(3, 2);
    assert(empty && unique && !repeated); // checks cleanup_unique_members_rule with native_pool_cleanup::a_repeated_member_name_never_qualifies in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn cleanup_name_must_match_its_original_counterpart() {
    proof { reveal_strlit("claim"); reveal_strlit("member"); }
    let original = cleanup_name_matches("claim", "claim");
    let unrelated = cleanup_name_matches("member", "claim");
    assert(original && !unrelated); // checks cleanup_name_rule with native_pool_cleanup::cleanup_name_must_match_its_original_counterpart in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn only_permanent_release_stops_pods_and_only_rollback_carries_a_guard() {
    let release = cleanup_parent_effects(CleanupCause::<u8>::PermanentRelease);
    let reclamation = cleanup_parent_effects(CleanupCause::<u8>::Reclamation);
    let rollback = cleanup_parent_effects(CleanupCause::CreateRollback(11u8));
    let ghost reclaimed = match reclamation { CleanupParentEffects::Delete(guard) => guard.is_none(), _ => false };
    let ghost rolled_back = match rollback { CleanupParentEffects::Delete(guard) => guard == Some(11), _ => false };
    assert(release is StopPods && reclaimed && rolled_back); // checks cleanup_parent_effects_rule with native_pool_cleanup::only_permanent_release_stops_pods_and_only_rollback_carries_a_guard in native_pool_cleanup::cleanup_parents_preserves_cause_and_read_order
}

pub fn replan_distinguishes_initial_checkpoint_from_late_discovery() {
    proof { reveal_strlit("native cleanup identities must be persisted first"); reveal_strlit("native cleanup discovered another member"); }
    let start = cleanup_replan_pending(CleanupPlanStage::BeforeDelete, false);
    let finish = cleanup_replan_pending(CleanupPlanStage::AfterDelete, false);
    let unchanged = cleanup_replan_pending(CleanupPlanStage::AfterDelete, true);
    assert(start is Some && start->Some_0@ == "native cleanup identities must be persisted first"@ && finish is Some && finish->Some_0@ == "native cleanup discovered another member"@ && unchanged.is_none()); // checks cleanup_replan_rule with native_pool_cleanup::replan_distinguishes_initial_checkpoint_from_late_discovery in native_pool_cleanup::cleanup_parents_preserves_cause_and_read_order
}

pub fn either_surviving_parent_keeps_cleanup_pending() {
    proof { reveal_strlit("native claim deletion remains pending"); reveal_strlit("native member deletion remains pending"); }
    let claim = cleanup_parent_pending(CleanupParentObservation::Claim(true));
    let member = cleanup_parent_pending(CleanupParentObservation::Members(1));
    let no_claim = cleanup_parent_pending(CleanupParentObservation::Claim(false));
    let no_members = cleanup_parent_pending(CleanupParentObservation::Members(0));
    assert(claim is Some && claim->Some_0@ == "native claim deletion remains pending"@ && member is Some && member->Some_0@ == "native member deletion remains pending"@ && no_claim.is_none() && no_members.is_none()); // checks cleanup_parent_pending_rule with native_pool_cleanup::either_surviving_parent_keeps_cleanup_pending in native_pool_cleanup::cleanup_parents_preserves_cause_and_read_order
}

pub fn cleanup_requires_claim_for_members_and_caps_the_plan() {
    let empty = cleanup_plan_bound(false, 0);
    let orphan = cleanup_plan_bound(false, 1);
    let exact = cleanup_plan_bound(true, 16);
    let over = cleanup_plan_bound(true, 17);
    assert(empty && !orphan && exact && !over); // checks cleanup_plan_bound_rule with native_pool_cleanup::cleanup_requires_claim_for_members_and_caps_the_plan in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn cleanup_uid_preserves_both_present_values() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = cleanup_recorded_uid(Some("a"), Some("a"));
    let wrong = cleanup_recorded_uid(Some("b"), Some("a"));
    let missing = cleanup_recorded_uid(None, Some("a"));
    let neither = cleanup_recorded_uid(None, None);
    assert(exact && !wrong && !missing && !neither); // checks cleanup_recorded_uid_rule with native_pool_cleanup::cleanup_uid_preserves_both_present_values in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn claim_capture_preserves_original_uid_and_already_assigned_member() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let initial = claim_capture_route(None, ("a", None));
    let assigned = claim_capture_route(Some(("a", None)), ("a", Some("a")));
    let unchanged = claim_capture_route(Some(("a", Some("a"))), ("a", Some("a")));
    let lost = claim_capture_route(Some(("a", Some("a"))), ("a", None));
    let changed = claim_capture_route(Some(("a", Some("a"))), ("a", Some("b")));
    let replaced = claim_capture_route(Some(("a", None)), ("b", None));
    assert(initial == ClaimCapture::Replace && assigned == ClaimCapture::Replace && unchanged == ClaimCapture::Keep && lost == ClaimCapture::Refuse && changed == ClaimCapture::Refuse && replaced == ClaimCapture::Refuse); // checks cleanup_claim_capture_rule with native_pool_cleanup::claim_capture_preserves_original_uid_and_already_assigned_member in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn member_capture_can_add_storage_but_never_replace_it() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let new = cleanup_member_capture(("a", None), ("a", Some("a")));
    let missing = cleanup_member_capture(("a", Some("a")), ("a", None));
    let changed = cleanup_member_capture(("a", Some("a")), ("a", Some("b")));
    let replaced = cleanup_member_capture(("a", None), ("b", None));
    assert(new == MemberCapture::Capture && missing == MemberCapture::Keep && changed == MemberCapture::Refuse && replaced == MemberCapture::Refuse); // checks cleanup_member_capture_rule with native_pool_cleanup::member_capture_can_add_storage_but_never_replace_it in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn pvc_replacement_requires_a_different_recorded_uid() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let new = cleanup_volume_replaced(None, "a");
    let exact = cleanup_volume_replaced(Some("a"), "a");
    let replaced = cleanup_volume_replaced(Some("a"), "b");
    assert(!new && !exact && replaced); // checks cleanup_volume_replaced_rule with native_pool_cleanup::pvc_replacement_requires_a_different_recorded_uid in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn native_volume_never_uses_legacy_delete_and_ownerless_volume_stays_retained() {
    let native = cleanup_owned_volume_route(true, 0);
    let owned_native = cleanup_owned_volume_route(true, 1);
    let retained = cleanup_owned_volume_route(false, 0);
    let owned = cleanup_owned_volume_route(false, 1);
    assert(native == VolumeRoute::Native && owned_native == VolumeRoute::Native && retained == VolumeRoute::Retained && owned == VolumeRoute::Owned); // checks cleanup_volume_route_rule with native_pool_cleanup::native_volume_never_uses_legacy_delete_and_ownerless_volume_stays_retained in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

pub fn retained_volume_requires_claim_member_and_original_pvc_uid() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let original = ("a", "a", "a");
    let exact = retained_volume_identity(("a", "a", Some("a")), original);
    let claim = retained_volume_identity(("b", "a", Some("a")), original);
    let member = retained_volume_identity(("a", "b", Some("a")), original);
    let pvc = retained_volume_identity(("a", "a", Some("b")), original);
    let missing = retained_volume_identity(("a", "a", None), original);
    assert(exact && !claim && !member && !pvc && !missing); // checks cleanup_retained_identity_rule with native_pool_cleanup::retained_volume_requires_claim_member_and_original_pvc_uid in native_pool_cleanup::native_pool_cleanup_uses_original_authority
}

}
