use cma_sandbox_adapter::home_annotation_patch_policy::*;
use vstd::prelude::*;

verus! {

pub fn sandbox_metadata_must_carry_all_three_original_fields() {
    proof { reveal_strlit("owner"); reveal_strlit("sandbox"); reveal_strlit("7"); reveal_strlit("other"); }
    let exact = home_annotation_metadata_matches(Some("owner"), Some("sandbox"), Some("7"), "owner", "sandbox", "7");
    let owner = home_annotation_metadata_matches(None, Some("sandbox"), Some("7"), "owner", "sandbox", "7");
    let sandbox = home_annotation_metadata_matches(Some("owner"), Some("other"), Some("7"), "owner", "sandbox", "7");
    let generation = home_annotation_metadata_matches(Some("owner"), Some("sandbox"), Some("other"), "owner", "sandbox", "7");
    assert(exact && !owner && !sandbox && !generation); // checks home_annotation_metadata_matches_rule with native_home_annotation_patch::sandbox_metadata_must_carry_all_three_original_fields in native_home_annotation_patch::sandbox_identity_uses_the_original_three_metadata_fields
}

pub fn unobserved_metadata_is_permitted_but_changed_metadata_conflicts() {
    proof { reveal_strlit("owner"); reveal_strlit("sandbox"); reveal_strlit("7"); reveal_strlit("other"); }
    let absent = home_annotation_metadata_conflicts(None, None, None, "owner", "sandbox", "7");
    let owner = home_annotation_metadata_conflicts(Some("other"), None, None, "owner", "sandbox", "7");
    let sandbox = home_annotation_metadata_conflicts(None, Some("other"), None, "owner", "sandbox", "7");
    let generation = home_annotation_metadata_conflicts(None, None, Some("other"), "owner", "sandbox", "7");
    assert(!absent && owner && sandbox && generation); // checks home_annotation_metadata_conflicts_rule with native_home_annotation_patch::unobserved_metadata_is_permitted_but_changed_metadata_conflicts in native_home_annotation_patch::sandbox_identity_uses_the_original_three_metadata_fields
}

pub fn conflict_readback_must_keep_the_original_object_name_and_uid() {
    proof { reveal_strlit("claim"); reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = home_annotation_object_matches("claim", Some("uid"), "claim", "uid");
    let wrong_name = home_annotation_object_matches("other", Some("uid"), "claim", "uid");
    let wrong_uid = home_annotation_object_matches("claim", Some("other"), "claim", "uid");
    assert(exact && !wrong_name && !wrong_uid); // checks home_annotation_object_matches_rule with native_home_annotation_patch::conflict_readback_must_keep_the_original_object_name_and_uid in native_home_annotation_patch::claim_patch_rechecks_the_original_identity_after_conflict
}

pub fn retry_requires_the_exact_conflict_and_remaining_budget() {
    proof { reveal_strlit("Conflict"); reveal_strlit("Other"); }
    let conflict = home_annotation_retry_conflict(409, "Conflict", 1);
    let wrong_reason = home_annotation_retry_conflict(409, "Other", 1);
    let wrong_code = home_annotation_retry_conflict(410, "Conflict", 1);
    let exhausted = home_annotation_retry_conflict(409, "Conflict", 0);
    assert(conflict && !wrong_reason && !wrong_code && !exhausted); // checks home_annotation_retry_conflict_rule with native_home_annotation_patch::retry_requires_the_exact_conflict_and_remaining_budget in native_home_annotation_patch::claim_patch_rechecks_the_original_identity_after_conflict
}

pub fn replay_retains_claim_member_and_pvc_identity() {
    proof { reveal_strlit("claim"); reveal_strlit("uid"); reveal_strlit("member"); reveal_strlit("member-uid"); reveal_strlit("pvc"); reveal_strlit("other"); }
    let original = HomeAnnotationOriginIdentity { claim_uid: "uid", claim_name: "claim", sandbox_name: Some("member"), sandbox_uid: "member-uid", pvc_uid: "pvc" };
    let other_pvc = HomeAnnotationOriginIdentity { pvc_uid: "other", ..original };
    let other_member = HomeAnnotationOriginIdentity { sandbox_name: None, ..original };
    let exact = home_annotation_retains_original_identity(original, original);
    let mismatch_pvc = home_annotation_retains_original_identity(other_pvc, original);
    let mismatch_member = home_annotation_retains_original_identity(other_member, original);
    assert(exact && !mismatch_pvc && !mismatch_member); // checks home_annotation_retains_original_identity_rule with native_home_annotation_patch::replay_retains_claim_member_and_pvc_identity in native_home_annotation_patch::home_origin_retains_every_identity_field
}

pub fn replay_requires_an_observed_claim_version() {
    proof { reveal_strlit("7"); reveal_strlit(""); }
    let present = home_annotation_has_claim_version("7");
    let missing = home_annotation_has_claim_version("");
    assert(present && !missing); // checks home_annotation_has_claim_version_rule with native_home_annotation_patch::replay_requires_an_observed_claim_version in native_home_annotation_patch::home_origin_retains_every_identity_field
}

pub fn home_publication_uses_target_and_original_annotation() {
    proof { reveal_strlit("expected"); reveal_strlit("previous"); }
    let claim_exact = home_annotation_action(Some("expected"), "expected", false, false);
    let sandbox_exact = home_annotation_action(Some("expected"), "expected", true, true);
    let incomplete_sandbox = home_annotation_action(Some("expected"), "expected", true, false);
    let claim_other = home_annotation_action(Some("previous"), "expected", false, false);
    let sandbox_other = home_annotation_action(Some("previous"), "expected", true, true);
    let missing = home_annotation_action(None, "expected", false, false);
    assert(claim_exact is Reuse && sandbox_exact is Reuse && incomplete_sandbox is Patch && claim_other is ValidateThenReuse && sandbox_other is ValidateThenPatch && missing is Patch); // checks home_annotation_action_rule with native_home_annotation_patch::home_publication_uses_target_and_original_annotation in native_home_annotation_patch::home_annotation_reuses_or_patches_and_checks_exact_visibility
}

pub fn home_patch_requires_exact_visible_text_and_sandbox_identity() {
    proof { reveal_strlit("expected"); reveal_strlit("previous"); }
    let claim = home_annotation_visible(Some("expected"), "expected", false, false);
    let sandbox = home_annotation_visible(Some("expected"), "expected", true, true);
    let incomplete = home_annotation_visible(Some("expected"), "expected", true, false);
    let different = home_annotation_visible(Some("previous"), "expected", true, true);
    let missing = home_annotation_visible(None, "expected", false, false);
    assert(claim && sandbox && !incomplete && !different && !missing); // checks home_annotation_visible_rule with native_home_annotation_patch::home_patch_requires_exact_visible_text_and_sandbox_identity in native_home_annotation_patch::home_annotation_reuses_or_patches_and_checks_exact_visibility
}

}
