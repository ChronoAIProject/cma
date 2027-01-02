//! Select the first eligible queue row and claim exactly the observed Interrupt.

use super::turn_rules::{turn_claim_window, turn_selection, ClaimWindow, SelectedCommand, TurnClaim};
use cma_sandbox_domain::command_ledger::{permits_claim, plan_lane_claim, ClaimIdentity, LaneClaimPlan};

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

/// One Agent's observed constraints on a command in its queue.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnQueueAgent {
    pub restart_order: Option<u64>,
    pub live: bool,
    pub stopping: bool,
    pub operation_blocks: bool,
    pub timeout_blocks: bool,
    pub ready: bool,
    pub work_settled: bool,
    pub active_turn: bool,
    pub prior_messages_delivered: bool,
    pub first_message_allows: bool,
}

/// The command's own observations before queue ordering.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnQueueFacts {
    pub order: u64,
    pub replacement: bool,
    pub message: bool,
    pub onboarding: bool,
    pub queued: bool,
    pub waiting_channel: bool,
    pub dispatched: bool,
    pub live_lease: bool,
    pub expired: bool,
    pub deferred: bool,
    pub agent: Option<TurnQueueAgent>,
}

// Rule — Keep replacement priority and durable order. A deferred message holds
// the lane, but an expired or stopped command may still be claimed for refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures turn_queue_entry_result(facts, row)))]
pub fn turn_queue_entry(facts: TurnQueueFacts) -> ((u8, u64), TurnQueueRow) {
    let priority = if facts.replacement { 0 } else { 1 };
    let available = facts.queued && !facts.dispatched && !facts.live_lease;
    let holds_messages = (available && !facts.expired && facts.deferred)
        || (facts.waiting_channel && !facts.dispatched && facts.message);
    let (before_restart, ready) = match facts.agent {
        None => (false, available),
        Some(agent) => {
            let before = match agent.restart_order {
                Some(order) => facts.order <= order,
                None => false,
            };
            let message_ready = !agent.timeout_blocks
                && agent.ready
                && (!facts.onboarding || agent.work_settled)
                && !agent.active_turn
                && agent.prior_messages_delivered
                && agent.first_message_allows;
            let ready = available && !before && (facts.expired || !agent.live || agent.stopping
                || (!facts.deferred && !agent.operation_blocks && (!facts.message || message_ready)));
            (before, ready)
        }
    };
    ((priority, facts.order), TurnQueueRow {
        before_restart, holds_messages, message: facts.message, ready,
    })
}

/// Inputs to the inline mutation after the exact Interrupt is selected.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnLaneFacts<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub holder: &'a str,
    pub expiry: &'a str,
    pub now: Option<u64>,
    pub expires_at: Option<u64>,
    pub valid_holder: bool,
    pub last_order: u64,
    pub order: u64,
    pub lane_live: bool,
    pub next_fence: u64,
    pub queued: bool,
    pub expired: bool,
    pub deferred: bool,
    pub dispatched: bool,
    pub same_agent: bool,
    pub command_live: bool,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnLaneAction<'a> {
    Invalid,
    Corrupt,
    Busy,
    Conflict,
    Write {
        agent: &'a str,
        command: &'a str,
        holder: &'a str,
        expiry: &'a str,
        fence: u64,
        following_fence: u64,
        revision: u64,
    },
}

// Rule — Validate the request, the lane order and the live lease before
// considering the command. Only a complete claim advances both counters.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures turn_lane_result(facts, action)))]
pub fn turn_lane(facts: TurnLaneFacts<'_>) -> TurnLaneAction<'_> {
    let duration = match (facts.now, facts.expires_at) {
        (Some(start), Some(end)) => end.checked_sub(start),
        _ => None,
    };
    if !facts.valid_holder || !matches!(duration, Some(1..=60)) {
        return TurnLaneAction::Invalid;
    }
    let (fence, following_fence) = match plan_lane_claim(
        facts.last_order, facts.order, facts.lane_live, facts.next_fence,
    ) {
        LaneClaimPlan::Corrupt => return TurnLaneAction::Corrupt,
        LaneClaimPlan::Busy => return TurnLaneAction::Busy,
        LaneClaimPlan::Claim { fence, following_fence } => (fence, following_fence),
    };
    if !facts.queued || (!facts.expired && facts.deferred) || facts.dispatched
        || !facts.same_agent || fence == 0 || facts.command_live
    {
        return TurnLaneAction::Conflict;
    }
    let Some(revision) = facts.revision.checked_add(1) else {
        return TurnLaneAction::Corrupt;
    };
    TurnLaneAction::Write {
        agent: facts.agent,
        command: facts.command,
        holder: facts.holder,
        expiry: facts.expiry,
        fence,
        following_fence,
        revision,
    }
}
