use cma_sandbox_adapter::hydration_policy::{hydration_publication_allowed, keep_publication_fence};
use cma_sandbox_adapter::runtime_status_policy::AdoptedRuntimeFields;
use cma_sandbox_contract::native_authority::{ClaimField, claim_field_eq};
use vstd::prelude::*;

verus! {

pub fn check_hydration_publication(
    candidate: (AdoptedRuntimeFields<'_>, &[ClaimField<'_>]),
    current: Option<(AdoptedRuntimeFields<'_>, &[ClaimField<'_>])>,
) {
    let result = hydration_publication_allowed(candidate, current);
    let ghost may_publish = current is None || {
        let (existing, home) = current->Some_0;
        &&& existing.sandbox@ == candidate.0.sandbox@
        &&& existing.own_credential == candidate.0.own_credential
        &&& existing.home_directory@ == candidate.0.home_directory@
        &&& home@.len() == candidate.1@.len()
        &&& forall|i: int| 0 <= i < home@.len() ==> claim_field_eq(#[trigger] home@[i], candidate.1@[i])
        &&& (existing.generation < candidate.0.generation
            || (existing.generation == candidate.0.generation
                && existing.image@ == candidate.0.image@
                && existing.spec@ == candidate.0.spec@
                && existing.contract@ == candidate.0.contract@))
    };
    assert(result == may_publish); // checks hydration_publication_rule with check_hydration_publication in hosted_hydration::publication_requires_exact_replay_or_successor
}

pub fn check_publication_fence(strong_count: usize) {
    let keep = keep_publication_fence(strong_count);
    let abandoned = keep_publication_fence(0);
    let first_holder = keep_publication_fence(1);
    assert(keep == (strong_count > 0) && !abandoned && first_holder); // checks keep_publication_fence_rule with check_publication_fence in hosted_hydration::publications_retain_live_fences_only
}

}
