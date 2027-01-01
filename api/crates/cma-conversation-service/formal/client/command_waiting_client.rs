use cma_conversation_service::agent_command_worker::waiting_rules::{claimable, queue_ended, Waiting, WorkKind, WorkLease, WorkState};
use vstd::prelude::*;

verus! {
    pub fn a_queue_ends_at_its_deadline() {
        let before = queue_ended(Some(100), Some(99));
        let at = queue_ended(Some(100), Some(100));
        let unknown_end = queue_ended(None, Some(100));
        let unknown_now = queue_ended(Some(100), None);
        assert(!before && at && !unknown_end && !unknown_now); // checks queue_ended_rule with command_waiting_client::a_queue_ends_at_its_deadline in command_worker_rules::a_queue_ends_at_its_deadline
    }

    pub fn only_free_queued_work_is_claimed(kind: WorkKind, deadline: Option<u64>) {
        let free = Waiting { kind, state: WorkState::Queued, dispatched: false, lease: WorkLease::Free, deadline };
        let open = claimable(free, Some(50));
        let leased = claimable(Waiting { lease: WorkLease::Until(Some(51)), ..free }, Some(50));
        let expired = claimable(Waiting { lease: WorkLease::Until(Some(50)), ..free }, Some(50));
        let undated = claimable(Waiting { lease: WorkLease::Until(None), ..free }, Some(50));
        let bound = claimable(Waiting { dispatched: true, ..free }, Some(50));
        let running = claimable(Waiting { state: WorkState::Running, ..free }, Some(50));
        let ended = claimable(Waiting { state: WorkState::Ended, ..free }, Some(50));
        assert(open && !leased && expired && undated && !bound && !running && !ended); // checks claimable_rule with command_waiting_client::only_free_queued_work_is_claimed in command_worker_rules::only_free_queued_work_is_claimed
    }
}
