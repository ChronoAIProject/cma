use cma_core_store::sandbox_storage::retirement_child_fence::rules::{
    child_fence_step, FenceObservation, FenceStep,
};
use vstd::prelude::*;

verus! {
    pub fn linked_child_fence_step(matched: u64, exists: bool) {
        let write = child_fence_step(FenceObservation::WriteMatched(matched));
        let parent = child_fence_step(FenceObservation::ParentPresent(exists));
        let updated = child_fence_step(FenceObservation::WriteMatched(1));
        let missed = child_fence_step(FenceObservation::WriteMatched(0));
        let absent = child_fence_step(FenceObservation::ParentPresent(false));
        let present = child_fence_step(FenceObservation::ParentPresent(true));
        let ghost exact_result =
            ((write is Allow) <==> matched == 1)
            && ((parent is Refuse) <==> exists)
            && (updated is Allow) && (missed is ReadParent)
            && (absent is Allow) && (present is Refuse);
        assert(exact_result); // checks child_fence_step_rule with retirement_child_fence_client::linked_child_fence_step in retirement_child_fence::requires_the_same_session_parent_observation_after_unmatched_writes
    }
}
