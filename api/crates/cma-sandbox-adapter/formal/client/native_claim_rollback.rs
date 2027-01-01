use cma_sandbox_adapter::native_claim_rollback_policy::*;
use vstd::prelude::*;

verus! {

pub fn rollback_tracks_the_exact_named_member() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = claim_rollback_member_matches("a", "a");
    let foreign = claim_rollback_member_matches("a", "b");
    assert(exact && !foreign); // checks claim_rollback_matches_rule with native_claim_rollback::rollback_tracks_the_exact_named_member in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

pub fn rollback_requires_the_same_member_name_and_uid_in_one_row() {
    proof { reveal_strlit("target"); reveal_strlit("other"); reveal_strlit("old"); reveal_strlit("uid"); }
    let members: &[(&str, &str)] = &[("target", "old"), ("other", "uid"), ("target", "uid")];
    let split: &[(&str, &str)] = &[("target", "old"), ("other", "uid")];
    proof {
        assert(members@ =~= seq![("target", "old"), ("other", "uid"), ("target", "uid")]);
        assert(split@ =~= seq![("target", "old"), ("other", "uid")]);
    }
    let exact = claim_rollback_has_member(members, "target", Some("uid"));
    let different_rows = claim_rollback_has_member(split, "target", Some("uid"));
    let name_only = claim_rollback_has_member(split, "target", None);
    assert(exact && !different_rows && name_only); // checks claim_rollback_members_rule with native_claim_rollback::rollback_requires_the_same_member_name_and_uid_in_one_row in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

pub fn refused_claim_owner_requires_original_kind_and_name() {
    proof { reveal_strlit("SandboxClaim"); reveal_strlit("Sandbox"); reveal_strlit("a"); reveal_strlit("b"); }
    let exact = claim_rollback_member_owner("SandboxClaim", "a", "a");
    let name = claim_rollback_member_owner("SandboxClaim", "a", "b");
    let kind = claim_rollback_member_owner("Sandbox", "a", "a");
    assert(exact && !name && !kind); // checks claim_rollback_owner_rule with native_claim_rollback::refused_claim_owner_requires_original_kind_and_name in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

pub fn refused_claim_owner_can_appear_after_other_owners() {
    proof { reveal_strlit("SandboxClaim"); reveal_strlit("Sandbox"); reveal_strlit("claim"); reveal_strlit("other"); }
    let owners: &[(&str, &str)] = &[("Sandbox", "claim"), ("SandboxClaim", "claim")];
    let split: &[(&str, &str)] = &[("Sandbox", "claim"), ("SandboxClaim", "other")];
    proof {
        assert(owners@ =~= seq![("Sandbox", "claim"), ("SandboxClaim", "claim")]);
        assert(split@ =~= seq![("Sandbox", "claim"), ("SandboxClaim", "other")]);
    }
    let owns = claim_rollback_has_claim_owner(owners, "claim");
    let foreign = claim_rollback_has_claim_owner(split, "claim");
    assert(owns && !foreign); // checks claim_rollback_owners_rule with native_claim_rollback::refused_claim_owner_can_appear_after_other_owners in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

pub fn any_single_live_related_member_blocks_claim_finality() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let unrelated = claim_rollback_member_blocks(Some("a"), "a", "b", "a", false, false);
    let namespace = claim_rollback_member_blocks(None, "a", "b", "a", false, false);
    let name = claim_rollback_member_blocks(Some("a"), "a", "a", "a", false, false);
    let recorded_member = claim_rollback_member_blocks(Some("a"), "a", "b", "a", true, false);
    let owned = claim_rollback_member_blocks(Some("a"), "a", "b", "a", false, true);
    assert(!unrelated && namespace && name && recorded_member && owned); // checks claim_rollback_blocks_rule with native_claim_rollback::any_single_live_related_member_blocks_claim_finality in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

pub fn refused_claim_has_no_receipt_or_bound_runtime() {
    let exact = claim_rollback_refusal_matches(false, false, false);
    let object = claim_rollback_refusal_matches(true, false, false);
    let recorded = claim_rollback_refusal_matches(false, true, false);
    let runtime = claim_rollback_refusal_matches(false, false, true);
    assert(exact && !object && !recorded && !runtime); // checks claim_rollback_refusal_rule with native_claim_rollback::refused_claim_has_no_receipt_or_bound_runtime in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

pub fn rollback_claim_requires_original_subject_and_generation() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = claim_rollback_subject_matches(("a", 1), ("a", 1));
    let different_subject = claim_rollback_subject_matches(("a", 1), ("b", 1));
    let different_generation = claim_rollback_subject_matches(("a", 2), ("a", 1));
    assert(exact && !different_subject && !different_generation); // checks claim_rollback_subject_rule with native_claim_rollback::rollback_claim_requires_original_subject_and_generation in native_claim_rollback::native_claim_rollback_checks_all_finality_witnesses
}

}
