use cma_operation_runner::fenced_timeout::turn_claim_rules::*;
use cma_operation_runner::fenced_timeout::turn_rules::{SelectedCommand, TurnClaim};
use vstd::prelude::*;

verus! {

pub fn check_turn_queue() {
    let held = TurnQueueRow { before_restart: false, holds_messages: true, message: true, ready: true };
    let ready = TurnQueueRow { before_restart: false, holds_messages: false, message: true, ready: true };
    let stop = TurnQueueRow { message: false, ..ready };
    let stale = TurnQueueRow { before_restart: true, ..held };
    let first_rows = [held, ready, stop, stop];
    let next_rows = [stale, ready, stop];
    let blocked_rows = [held, ready];
    let first = turn_queue(&first_rows);
    let next = turn_queue(&next_rows);
    let blocked = turn_queue(&blocked_rows);
    let empty = turn_queue(&[]);
    assert(first == Some(2usize) && next == Some(1usize) && blocked is None && empty is None) by { // checks turn_queue_result with turn_claim_client::check_turn_queue in fenced_timeout::turn_claim::held_messages_do_not_hide_the_first_ready_control
        assert(turn_messages_held(&first_rows, 1));
        assert(turn_messages_held(&first_rows, 2));
        assert(!turn_row_eligible(&first_rows, 0));
        assert(!turn_row_eligible(&first_rows, 1));
        assert(turn_row_eligible(&first_rows, 2));
        assert(!turn_messages_held(&next_rows, 2)) by {
            assert forall|j: int| 0 <= j < 2 implies next_rows@[j].before_restart || !next_rows@[j].holds_messages by {};
        }
        assert(!turn_row_eligible(&next_rows, 0));
        assert(turn_row_eligible(&next_rows, 1));
        assert(turn_messages_held(&blocked_rows, 1));
        assert(turn_messages_held(&blocked_rows, 2));
        assert(!turn_row_eligible(&blocked_rows, 0));
        assert(!turn_row_eligible(&blocked_rows, 1));
    }
}

pub fn check_turn_interrupt() {
    proof { reveal_strlit("a"); reveal_strlit("stop"); reveal_strlit("worker"); reveal_strlit("other"); reveal_strlit("deadline"); }
    let seen = SelectedCommand { id: "stop", revision: 5 };
    let claim = TurnClaim { agent: "a", command: "stop", holder: "worker", fence: 7 };
    let facts = InterruptObservation {
        observed: seen, selected: Some(seen), same_record: true, interrupt: true,
        proposed: claim, agent: "a", now: Some(10), deadline: Some(11), deadline_text: "deadline",
    };
    let ask = turn_interrupt::<u64, u64>(facts, InterruptLane::Untried);
    let expired = turn_interrupt::<u64, u64>(InterruptObservation { now: Some(11), ..facts }, InterruptLane::Untried);
    let competing = turn_interrupt::<u64, u64>(InterruptObservation {
        selected: Some(SelectedCommand { id: "other", revision: 5 }), ..facts
    }, InterruptLane::Untried);
    let busy = turn_interrupt::<u64, u64>(facts, InterruptLane::Busy);
    let failed = turn_interrupt::<u64, u64>(facts, InterruptLane::Failed(23));
    let granted = turn_interrupt::<u64, u64>(facts, InterruptLane::Claimed {
        actual: Some(claim), live: true, result: 5,
    });
    let stale = turn_interrupt::<u64, u64>(facts, InterruptLane::Claimed {
        actual: Some(TurnClaim { fence: 8, ..claim }), live: true, result: 5,
    });
    let foreign = turn_interrupt::<u64, u64>(facts, InterruptLane::Claimed {
        actual: Some(TurnClaim { holder: "other", ..claim }), live: true, result: 5,
    });
    let ghost exact = ask == InterruptStep::Claim { agent: "a", holder: "worker", deadline: "deadline" }
        && expired is Stale && competing is Stale && busy is Stale && failed == InterruptStep::Failed(23u64)
        && granted == InterruptStep::Granted(5u64) && stale is Stale && foreign is Stale;
    assert(exact); // checks turn_interrupt_result with turn_claim_client::check_turn_interrupt in fenced_timeout::turn_claim::only_the_observed_live_interrupt_keeps_its_exact_lane
}

pub fn check_turn_queue_entry() {
    let agent = TurnQueueAgent {
        restart_order: None, live: true, stopping: false, operation_blocks: false,
        timeout_blocks: false, ready: true, work_settled: true, active_turn: false,
        prior_messages_delivered: true, first_message_allows: true,
    };
    let facts = TurnQueueFacts {
        order: 7, replacement: true, message: true, onboarding: true, queued: true,
        waiting_channel: false, dispatched: false, live_lease: false, expired: false,
        deferred: false, agent: Some(agent),
    };
    let picked = turn_queue_entry(facts);
    let held = turn_queue_entry(TurnQueueFacts { deferred: true, ..facts });
    let refused = turn_queue_entry(TurnQueueFacts {
        expired: true, deferred: true, agent: Some(TurnQueueAgent { operation_blocks: true, ..agent }), ..facts
    });
    let before = turn_queue_entry(TurnQueueFacts {
        agent: Some(TurnQueueAgent { restart_order: Some(7), ..agent }), ..facts
    });
    let ghost exact = picked.0 == (0u8, 7u64) && picked.1.ready && !picked.1.holds_messages
        && held.1.holds_messages && !held.1.ready && refused.1.ready && !refused.1.holds_messages
        && before.1.before_restart && !before.1.ready;
    assert(exact); // checks turn_queue_entry_result with turn_claim_client::check_turn_queue_entry in fenced_timeout::turn_claim::queue_priority_readiness_and_restart_order_are_exact
}

pub fn check_turn_lane() {
    let facts = TurnLaneFacts {
        agent: "agent", command: "command", holder: "holder", expiry: "expiry",
        now: Some(10), expires_at: Some(20), valid_holder: true, last_order: 7,
        order: 7, lane_live: false, next_fence: 9, queued: true, expired: false,
        deferred: false, dispatched: false, same_agent: true, command_live: false, revision: 8,
    };
    let write = turn_lane(facts);
    let invalid = turn_lane(TurnLaneFacts { valid_holder: false, order: 8, ..facts });
    let late = turn_lane(TurnLaneFacts { expires_at: Some(71), ..facts });
    let order = turn_lane(TurnLaneFacts { order: 8, lane_live: true, ..facts });
    let busy = turn_lane(TurnLaneFacts { lane_live: true, next_fence: u64::MAX, ..facts });
    let exhausted = turn_lane(TurnLaneFacts { next_fence: i64::MAX as u64, queued: false, ..facts });
    let conflict = turn_lane(TurnLaneFacts { deferred: true, revision: u64::MAX, ..facts });
    let over = turn_lane(TurnLaneFacts { revision: u64::MAX, ..facts });
    let ghost exact = write == TurnLaneAction::Write {
        agent: "agent", command: "command", holder: "holder", expiry: "expiry",
        fence: 9, following_fence: 10, revision: 9,
    } && invalid is Invalid && late is Invalid && order is Corrupt && busy is Busy
       && exhausted is Corrupt && conflict is Conflict && over is Corrupt;
    assert(exact); // checks turn_lane_result with turn_claim_client::check_turn_lane in fenced_timeout::turn_claim::lane_refusals_precede_the_exact_command_and_fence_update
}
}
