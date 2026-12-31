use cma_sandbox_contract::native_authority::same_native_claim_fields;

use super::runtime_status_policy::adopted_runtime_matches_rule;

verus! {

pub open spec fn hydration_publication_rule(
    candidate: (AdoptedRuntimeFields, &[ClaimField]),
    current: Option<(AdoptedRuntimeFields, &[ClaimField])>,
) -> bool {
    match current {
        None => true,
        Some(held) => {
            adopted_runtime_matches_rule(candidate, Some(held))
                || (held.0.generation < candidate.0.generation
                    && held.0.sandbox@ == candidate.0.sandbox@
                    && held.0.own_credential == candidate.0.own_credential
                    && held.0.home_directory@ == candidate.0.home_directory@
                    && same_native_claim_fields(held.1, candidate.1))
        }
    }
}

pub open spec fn keep_publication_fence_rule(strong_count: usize) -> bool {
    strong_count != 0
}

}
