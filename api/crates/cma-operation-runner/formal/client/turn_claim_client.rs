use cma_operation_runner::fenced_timeout::turn_claim_rules::*;
use cma_operation_runner::fenced_timeout::turn_rules::{SelectedCommand, TurnClaim};
use vstd::prelude::*;

verus! {

pub fn check_turn_queue() {
    let held = TurnQueueRow { before_restart: false, holds_messages: true, message: true, ready: true };
    let ready = TurnQueueRow { before_restart: false, holds_messages: false, message: true, ready: true };
    let stop = TurnQueueRow { message: false, ..ready };
    let stale = TurnQueueRow { before_restart: true, ..held };
    let first = turn_queue(&[held, ready, stop, stop]);
    let next = turn_queue(&[stale, ready, stop]);
    let blocked = turn_queue(&[held, ready]);
    let empty = turn_queue(&[]);
    assert(first == Some(2usize) && next == Some(1usize) && blocked is None && empty is None); // checks turn_queue_result with turn_claim_client::check_turn_queue in fenced_timeout::turn_claim::held_messages_do_not_hide_the_first_ready_control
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
}
