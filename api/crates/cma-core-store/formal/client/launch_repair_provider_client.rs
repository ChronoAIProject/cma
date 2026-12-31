use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
    launch_claim_identity, launch_controller_identity, LaunchClaimIdentity,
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
            assert(!'u'.is_whitespace());
            assert(!'v'.is_whitespace());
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
            assert(!'c'.is_whitespace());
            assert(!'v'.is_whitespace());
        }
        assert(exact && !foreign && !absent && !invalid); // checks launch_controller_identity_rule with launch_repair_provider_client::only_the_original_controller_is_reused in launch_repair_readback::provider_custody_keeps_exact_generation_claim_and_controller
    }
}
