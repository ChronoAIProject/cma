use cma_conversation_service::agent_command_worker::claim_rules::{
    claim_matches, ended_stop_recovery, lane_wait, late_stop, lease_end, planned_stop, ClaimView, LaneWait, LastOperation,
    LeaseEnd,
};
use cma_conversation_service::agent_command_worker::waiting_rules::{Waiting, WorkKind, WorkLease, WorkState};
use vstd::prelude::*;

verus! {
    pub fn waiting(kind: WorkKind, lease: WorkLease, deadline: Option<u64>) -> (work: Waiting)
        ensures work == (Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }),
    {
        Waiting { kind, state: WorkState::Queued, dispatched: false, lease, deadline }
    }

    pub fn a_stop_lease_ends_with_its_queue(lease: WorkLease) {
        let stop = waiting(WorkKind::Interrupt, lease, Some(100));
        let followup = waiting(WorkKind::Followup, lease, Some(100));
        let early = lease_end(stop, Some(50), Some(80));
        let capped = lease_end(stop, Some(80), Some(110));
        let ended = lease_end(stop, Some(100), Some(130));
        let message = lease_end(followup, Some(100), Some(130));
        assert(early is Full && capped is AtDeadline && ended is QueueEnded && message is Full); // checks lease_end_rule with command_claim_client::a_stop_lease_ends_with_its_queue in command_worker_rules::a_stop_lease_ends_with_its_queue
    }

    pub fn only_a_capped_stop_is_planned(deadline: &str) {
        proof { reveal_strlit("10"); reveal_strlit("11"); assert("10"@[1] != "11"@[1]); }
        let capped = planned_stop(WorkKind::Interrupt, deadline, deadline, true);
        let early = planned_stop(WorkKind::Interrupt, "10", "11", true);
        let unproved = planned_stop(WorkKind::Interrupt, deadline, deadline, false);
        let message = planned_stop(WorkKind::Followup, deadline, deadline, true);
        assert(capped && !early && !unproved && !message); // checks planned_stop_rule with command_claim_client::only_a_capped_stop_is_planned in command_worker_rules::only_a_capped_stop_is_planned
    }

    pub fn a_claim_follows_the_observed_command(holder: &str, agent: &str, key: &str, turn: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let seen = ClaimView { holder, agent, key, target_turn: Some(turn), revision: 7 };
        let next = ClaimView { revision: 8, ..seen };
        let exact = claim_matches(seen, next, true, false);
        let skipped = claim_matches(seen, ClaimView { revision: 9, ..seen }, true, false);
        let unchanged = claim_matches(seen, seen, true, false);
        let other_turn = claim_matches(seen, ClaimView { target_turn: None, ..next }, true, false);
        let other_holder = claim_matches(ClaimView { holder: "a", ..seen }, ClaimView { holder: "b", ..next }, true, false);
        let other_agent = claim_matches(ClaimView { agent: "a", ..seen }, ClaimView { agent: "b", ..next }, true, false);
        let other_key = claim_matches(ClaimView { key: "a", ..seen }, ClaimView { key: "b", ..next }, true, false);
        let other_receipt = claim_matches(seen, next, false, false);
        let bound = claim_matches(seen, next, true, true);
        let last = claim_matches(ClaimView { revision: u64::MAX, ..seen }, ClaimView { revision: 0, ..seen }, true, false);
        assert(exact && !skipped && !unchanged && !other_turn && !other_holder && !other_agent && !other_key && !other_receipt && !bound && !last); // checks claim_matches_rule with command_claim_client::a_claim_follows_the_observed_command in command_worker_rules::a_claim_follows_the_observed_command
    }

    pub fn only_a_blocking_stop_is_retired(blocks: bool) {
        proof { reveal_strlit("active"); reveal_strlit("paused"); reveal_strlit("ready"); reveal_strlit("working"); assert("active"@[0] != "paused"@[0] && "ready"@[0] != "working"@[0]); }
        let stop = ended_stop_recovery(WorkKind::Followup, "active", "ready", LastOperation::Stop { blocks });
        let other = ended_stop_recovery(WorkKind::Followup, "active", "ready", LastOperation::Other { blocks });
        let paused = ended_stop_recovery(WorkKind::Followup, "paused", "ready", LastOperation::Stop { blocks });
        let working = ended_stop_recovery(WorkKind::Followup, "active", "working", LastOperation::Stop { blocks });
        let control = ended_stop_recovery(WorkKind::Interrupt, "active", "ready", LastOperation::Stop { blocks });
        assert(stop == blocks && !other && !paused && !working && !control); // checks ended_stop_recovery_rule with command_claim_client::only_a_blocking_stop_is_retired in command_worker_rules::only_a_blocking_stop_is_retired
    }

    pub fn a_wait_names_its_first_reason(timeout: bool, undelivered: bool) {
        let operation = lane_wait(LastOperation::Other { blocks: true }, timeout, undelivered);
        let timed = lane_wait(LastOperation::Absent, true, undelivered);
        let message = lane_wait(LastOperation::Stop { blocks: false }, false, true);
        let lane = lane_wait(LastOperation::Absent, false, false);
        assert(operation is Operation && timed is Timeout && message is Message && lane is Lane); // checks lane_wait_rule with command_claim_client::a_wait_names_its_first_reason in command_worker_rules::a_wait_names_its_first_reason
    }

    pub fn a_late_stop_looks_again_soon(lease: WorkLease) {
        let stop = waiting(WorkKind::Interrupt, lease, Some(100));
        let late = late_stop(stop, Some(100));
        let early = late_stop(stop, Some(99));
        let message = late_stop(waiting(WorkKind::Followup, lease, Some(100)), Some(100));
        assert(late && !early && !message); // checks late_stop_rule with command_claim_client::a_late_stop_looks_again_soon in command_worker_rules::a_late_stop_looks_again_soon
    }
}
