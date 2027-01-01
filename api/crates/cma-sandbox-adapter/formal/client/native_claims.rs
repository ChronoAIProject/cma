use cma_sandbox_adapter::native_claims_policy::*;
use vstd::prelude::*;

verus! {

pub fn only_missing_claims_enter_the_create_path() {
    let reused = native_claim_plan::<u8, u8>(Some(7), None);
    let observed = native_claim_plan(Some(7u8), Some(3u8));
    let numbered = native_claim_plan(None::<u8>, Some(3u8));
    let ordinary = native_claim_plan::<u8, u8>(None, None);
    assert(reused == NativeClaimPlan::Reuse(7) && observed == NativeClaimPlan::Observe(7, 3) && numbered == NativeClaimPlan::Create(Some(3)) && ordinary == NativeClaimPlan::Create(None)); // checks native_claim_plan_rule with native_claims::only_missing_claims_enter_the_create_path in native_claims::claim_lookup_preserves_journal_and_missing_binding_order
}

pub fn retained_name_and_uid_are_both_required() {
    proof { reveal_strlit("claim"); reveal_strlit("other"); }
    let valid = native_claim_matches_receipt("claim", "claim", true);
    let renamed = native_claim_matches_receipt("claim", "other", true);
    let invalid_uid = native_claim_matches_receipt("claim", "claim", false);
    assert(valid && !renamed && !invalid_uid); // checks native_claim_matches_receipt_rule with native_claims::retained_name_and_uid_are_both_required in native_claims::observed_claim_keeps_its_original_identity_and_assignment
}

pub fn an_assigned_claim_cannot_lose_or_change_its_member() {
    proof { reveal_strlit("member"); reveal_strlit("other"); }
    let newly_assigned = native_claim_assignment_matches(None, Some("member"));
    let retained = native_claim_assignment_matches(Some("member"), Some("member"));
    let changed = native_claim_assignment_matches(Some("member"), Some("other"));
    let lost = native_claim_assignment_matches(Some("member"), None);
    assert(newly_assigned && retained && !changed && !lost); // checks native_claim_assignment_rule with native_claims::an_assigned_claim_cannot_lose_or_change_its_member in native_claims::observed_claim_keeps_its_original_identity_and_assignment
}

pub fn every_override_disqualifies_the_claim() {
    let clean = native_claim_no_overrides(NativeClaimOverrideShape::Array(0), NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Object(0), NativeClaimOverrideShape::Missing);
    let env = native_claim_no_overrides(NativeClaimOverrideShape::Object(0), NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Missing);
    let volume = native_claim_no_overrides(NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Array(1), NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Missing);
    let lifecycle = native_claim_no_overrides(NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Other, NativeClaimOverrideShape::Missing);
    let metadata = native_claim_no_overrides(NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Missing, NativeClaimOverrideShape::Object(1));
    assert(clean && !env && !volume && !lifecycle && !metadata); // checks native_claim_no_overrides_rule with native_claims::every_override_disqualifies_the_claim in native_claims::claim_overrides_use_exact_raw_container_shapes
}

pub fn journaled_claim_requires_key_then_scope() {
    let ordinary = native_claim_journal(None::<u8>, None, None::<u8>);
    let missing_both = native_claim_journal(Some(7u8), None, None::<u8>);
    let missing_key = native_claim_journal(Some(7u8), None, Some(9u8));
    let missing_scope = native_claim_journal(Some(7u8), Some("key"), None::<u8>);
    let admitted = native_claim_journal(Some(7u8), Some("key"), Some(9u8));
    let admitted_matches = match admitted {
        NativeClaimJournal::Journaled(key, scope) => key == 7 && scope == 9,
        _ => false,
    };
    assert(ordinary is Ordinary && missing_both is MissingKey && missing_key is MissingKey && missing_scope is MissingScope && admitted_matches); // checks native_claim_journal_rule with native_claims::journaled_claim_requires_key_then_scope in native_claims::claim_journal_requires_key_before_scope
}

pub fn only_provider_not_found_is_successful_delete_absence() {
    let absent = native_claim_delete_was_absent(404);
    let denied = native_claim_delete_was_absent(403);
    let changed = native_claim_delete_was_absent(409);
    assert(absent && !denied && !changed); // checks native_claim_delete_absence_rule with native_claims::only_provider_not_found_is_successful_delete_absence in native_claims::delete_confirms_after_read_and_uses_actual_preconditions
}

}
