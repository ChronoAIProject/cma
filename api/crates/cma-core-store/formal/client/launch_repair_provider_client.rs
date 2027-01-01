use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
    launch_authority, launch_claim_identity, launch_claim_retained, launch_controller, launch_controller_identity,
    LaunchAuthority, LaunchClaimIdentity, LaunchPreviousTarget,
};
use vstd::prelude::*;

verus! {
    pub fn generation_and_original_name_are_required() {
        let claim = LaunchClaimIdentity { name: "claim-a", uid: "u", sandbox: Some("sbx") };
        let foreign = LaunchClaimIdentity { name: "claim-b", uid: "u", sandbox: Some("sbx") };
        let exact = launch_claim_identity(Some(7), 7, &claim, &claim, "v");
        let old = launch_claim_identity(Some(6), 7, &claim, &claim, "v");
        let wrong = launch_claim_identity(Some(7), 7, &claim, &foreign, "v");
        let blank = launch_claim_identity(Some(7), 7, &claim, &claim, "");
        proof {
            reveal_strlit("claim-a");
            reveal_strlit("claim-b");
            reveal_strlit("u");
            reveal_strlit("v");
            reveal_strlit("sbx");
            reveal_strlit("");
            assert(!"u"@[0].is_whitespace());
            assert(!"v"@[0].is_whitespace());
            assert("claim-a"@[6] != "claim-b"@[6]);
        }
        assert(exact && !old && !wrong && !blank); // checks launch_claim_identity_rule with launch_repair_provider_client::generation_and_original_name_are_required in launch_repair_readback::provider_custody_keeps_exact_generation_claim_and_controller
    }

    pub fn only_the_original_controller_is_reused() {
        let before = Some(("u", "v"));
        let exact = launch_controller_identity("alloc-a", "alloc-a", before, before, Some(("c", "v")));
        let foreign = launch_controller_identity("alloc-a", "alloc-b", before, before, Some(("c", "v")));
        let absent = launch_controller_identity("alloc-a", "alloc-a", None, before, None);
        let invalid = launch_controller_identity("alloc-a", "alloc-a", before, None, Some(("", "v")));
        proof {
            reveal_strlit("alloc-a");
            reveal_strlit("alloc-b");
            reveal_strlit("u");
            reveal_strlit("v");
            reveal_strlit("c");
            reveal_strlit("");
            assert(!"c"@[0].is_whitespace());
            assert(!"v"@[0].is_whitespace());
            assert("alloc-a"@[6] != "alloc-b"@[6]);
        }
        assert(exact && !foreign && !absent && !invalid); // checks launch_controller_identity_rule with launch_repair_provider_client::only_the_original_controller_is_reused in launch_repair_readback::provider_custody_keeps_exact_generation_claim_and_controller
    }

    pub fn native_authority_and_claim_belong_together() {
        let without = launch_authority::<u64, u64>(None, false, None);
        let claimed = launch_authority::<u64, u64>(Some(4), true, Some(9));
        let lost_claim = launch_authority::<u64, u64>(Some(4), true, None);
        let lost_authority = launch_authority::<u64, u64>(None, true, Some(9));
        let ghost exact = without is Unclaimed
            && (claimed matches LaunchAuthority::Claimed(authority, claim) && authority == 4 && claim == 9)
            && lost_claim is Refused && lost_authority is Refused;
        assert(exact); // checks launch_authority_rule with launch_repair_provider_client::native_authority_and_claim_belong_together in launch_repair_readback::native_authority_and_claim_belong_together
    }

    pub fn a_controller_needs_a_target_under_the_same_custody() {
        let absent = launch_controller(LaunchPreviousTarget::Absent);
        let unreadable = launch_controller(LaunchPreviousTarget::Malformed);
        let other = launch_controller(LaunchPreviousTarget::Foreign);
        let same = launch_controller(LaunchPreviousTarget::Allocation { same_custody: true });
        let changed = launch_controller(LaunchPreviousTarget::Allocation { same_custody: false });
        assert(absent is Unset && unreadable is Corrupt && other is Refused && same is Retained && changed is Refused); // checks launch_controller_rule with launch_repair_provider_client::a_controller_needs_a_target_under_the_same_custody in launch_repair_readback::a_controller_needs_a_target_under_the_same_custody
    }

    pub fn a_claim_needs_its_request_and_its_identity(request: &u64, other: &u64)
        requires *request != *other,
    {
        let claim = LaunchClaimIdentity { name: "claim-a", uid: "u", sandbox: Some("sbx") };
        proof {
            reveal_strlit("u");
            reveal_strlit("v");
            assert(!"u"@[0].is_whitespace());
            assert(!"v"@[0].is_whitespace());
        }
        let same = |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == *right), { *left == *right };
        let kept = launch_claim_retained((request, request), same, Some(7), 7, &claim, &claim, "v");
        let replaced = launch_claim_retained((request, other), same, Some(7), 7, &claim, &claim, "v");
        let old = launch_claim_retained((request, request), same, Some(6), 7, &claim, &claim, "v");
        assert(kept && !replaced && !old); // checks launch_claim_retained_rule with launch_repair_provider_client::a_claim_needs_its_request_and_its_identity in launch_repair_readback::a_claim_needs_its_request_and_its_identity
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::*;

    /// The same inputs have one answer.
    proof fn launch_claim_retained_has_one_answer<R, Call1: FnOnce(&R, &R) -> bool>(
        requests: (&R, &R), same_request: Call1, current_generation: Option<u64>, claim_generation: u64, claim: &LaunchClaimIdentity<'_>, authority: &LaunchClaimIdentity<'_>, resource_version: &str, one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same_request, requests.0, requests.1),
            launch_claim_retained_rule(requests, same_request, current_generation, claim_generation, claim, authority, resource_version, one),
            launch_claim_retained_rule(requests, same_request, current_generation, claim_generation, claim, authority, resource_version, other),
        ensures
            one == other,
    {
    }
}
