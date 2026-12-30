use cma_core_store::command_worker_claim::rules::*;
use vstd::prelude::*;

verus! {
    fn ordering(held: bool, stale: bool, row_holds: bool, message: bool) {
        let skipped = candidate(false, true, true, true);
        assert(skipped == Candidate::Skip {message_held: false}); // checks worker_candidate_rule with command_worker_claim_client::ordering in command_worker_claim::stale_work_does_not_hold_the_lane_and_controls_can_pass_a_hold
        let control = candidate(true, false, false, false);
        assert(control == Candidate::Check {message_held: true});
        let blocked = candidate(true, false, false, true);
        assert(blocked == Candidate::Skip {message_held: true});
        if let Candidate::Check {message_held} = candidate(held, stale, row_holds, message) {
            assert(!stale && (message ==> !message_held));
        }
    }

    fn fence(matched: bool) {
        let refused = parent_fence(false);
        assert(refused == Parent::ReadPresence); // checks worker_parent_fence_rule with command_worker_claim_client::fence in command_worker_claim::unmatched_parent_write_requires_presence_read
        let accepted = parent_fence(true);
        assert(accepted == Parent::Current);
        if let Parent::Current = parent_fence(matched) { assert(matched); }
    }
}
