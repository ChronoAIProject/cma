//! Select the first eligible queue row and claim exactly the observed Interrupt.

use super::turn_rules::{turn_claim_window, turn_selection, ClaimWindow, SelectedCommand, TurnClaim};
use cma_sandbox_domain::command_ledger::{permits_claim, ClaimIdentity};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_claim_rules_spec.rs");

/// Facts in stable queue priority order at the first clock sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnQueueRow {
    pub before_restart: bool,
    pub holds_messages: bool,
    pub message: bool,
    pub ready: bool,
}

// Rule — A prior live hold suppresses only messages. A skipped predecessor
// from a previous owner cannot hold the queue. Keep the earliest eligible row.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures turn_queue_result(queue, row)))]
pub fn turn_queue(queue: &[TurnQueueRow]) -> Option<usize> {
    let mut index = 0;
    let mut held = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= queue.len(),
            held <==> turn_messages_held(queue, index as int),
            forall|i: int| 0 <= i < index ==> !#[trigger] turn_row_eligible(queue, i),
        decreases queue.len() - index,
    ))]
    while index < queue.len() {
        let row = queue[index];
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(turn_messages_held(queue, index as int + 1) <==>
                turn_messages_held(queue, index as int) || (!row.before_restart && row.holds_messages));
        }
        if !row.before_restart {
            held = held || row.holds_messages;
            if row.ready && !(held && row.message) {
                return Some(index);
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! { assert(!turn_row_eligible(queue, index as int)); }
        index += 1;
    }
    None
}

/// The worker's original evidence and the exact queue row selected at the first sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InterruptObservation<'a> {
    pub observed: SelectedCommand<'a>,
    pub selected: Option<SelectedCommand<'a>>,
    pub same_record: bool,
    pub interrupt: bool,
    pub proposed: TurnClaim<'a>,
    pub agent: &'a str,
    pub now: Option<u64>,
    pub deadline: Option<u64>,
    pub deadline_text: &'a str,
}

/// A successful lane mutation still has to establish the proposed claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InterruptLane<'a, T, E> {
    Untried,
    Busy,
    Failed(E),
    Claimed { actual: Option<TurnClaim<'a>>, live: bool, result: T },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InterruptStep<'a, T, E> {
    Stale,
    Claim { agent: &'a str, holder: &'a str, deadline: &'a str },
    Failed(E),
    Granted(T),
}

// Rule — Only the fully observed, unexpired Interrupt may ask its lane.
// Keep the exact error or require the exact live proposal before returning the
// mutated command, lane and original row together.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures turn_interrupt_result(facts, lane, step)))]
pub fn turn_interrupt<'a, T, E>(
    facts: InterruptObservation<'a>,
    lane: InterruptLane<'a, T, E>,
) -> InterruptStep<'a, T, E> {
    let Some(selected) = facts.selected else {
        return InterruptStep::Stale;
    };
    if !turn_selection(Some(facts.observed), selected)
        || !facts.same_record
        || !facts.interrupt
        || matches!(turn_claim_window(facts.now, None, facts.deadline), ClaimWindow::Expired)
    {
        return InterruptStep::Stale;
    }
    match lane {
        InterruptLane::Untried => InterruptStep::Claim {
            agent: facts.agent,
            holder: facts.proposed.holder,
            deadline: facts.deadline_text,
        },
        InterruptLane::Busy => InterruptStep::Stale,
        InterruptLane::Failed(error) => InterruptStep::Failed(error),
        InterruptLane::Claimed { actual, live, result } => {
            let Some(actual) = actual else {
                return InterruptStep::Stale;
            };
            let proposed = ClaimIdentity {
                agent: facts.proposed.agent,
                command: facts.proposed.command,
                holder: facts.proposed.holder,
                fence: facts.proposed.fence,
            };
            let held = ClaimIdentity {
                agent: actual.agent,
                command: actual.command,
                holder: actual.holder,
                fence: actual.fence,
            };
            if permits_claim(proposed, held, live) {
                InterruptStep::Granted(result)
            } else {
                InterruptStep::Stale
            }
        }
    }
}
