//! What the stored receipt and outcome of a Stop prove, and when its target is lost.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CancelPresence {
    Read,
    Without,
    Corrupt,
}

// Rule — A command without the receipt of a Stop must not hold the outcome or the recheck of a Stop either.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancel_presence_rule(receipt, outcome, recheck, result)))]
pub fn cancel_presence(receipt: bool, outcome: bool, recheck: bool) -> CancelPresence {
    if receipt {
        CancelPresence::Read
    } else if outcome || recheck {
        CancelPresence::Corrupt
    } else {
        CancelPresence::Without
    }
}

/// The stored receipt of a Stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CancelReceipt<'a> {
    pub op_key: Option<&'a str>,
    pub deadline: Option<&'a str>,
    pub fence: u64,
    pub turn: u64,
    pub generation: u64,
}

/// What the command of a Stop says about the same receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopCommand<'a> {
    pub interrupt: bool,
    pub op_key: &'a str,
    pub deadline: &'a str,
    pub turn: u64,
    pub dispatched_generation: Option<u64>,
}

// Rule — The receipt of a Stop must name the operation, deadline and turn of its own command, and the runtime to which that command was sent.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures cancel_receipt_rule(receipt, stop, holds)))]
pub fn cancel_receipt_holds(receipt: CancelReceipt<'_>, stop: StopCommand<'_>) -> bool {
    stop.interrupt
        && receipt.fence > 0
        && receipt.turn > 0
        && receipt.generation > 0
        && receipt.turn == stop.turn
        && match receipt.deadline {
            Some(deadline) => deadline == stop.deadline,
            None => false,
        }
        && match receipt.op_key {
            Some(op_key) => op_key == stop.op_key,
            None => false,
        }
        && match stop.dispatched_generation {
            Some(generation) => generation == receipt.generation,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutcomePresence {
    Read,
    Without,
    Missing,
    Unexpected,
}

// Rule — A completed Stop must hold a readable outcome, and no other Stop may hold one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outcome_presence_rule(completed, stored, readable, result)))]
pub fn outcome_presence(completed: bool, stored: bool, readable: bool) -> OutcomePresence {
    match (completed, stored, readable) {
        (true, _, true) => OutcomePresence::Read,
        (true, _, false) => OutcomePresence::Missing,
        (false, true, _) => OutcomePresence::Unexpected,
        (false, false, _) => OutcomePresence::Without,
    }
}

/// The stored outcome of a completed Stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopOutcome<'a> {
    pub op_key: Option<&'a str>,
    pub fence: u64,
    pub cutoff: u64,
    pub turn: u64,
    pub generation: u64,
    pub readable_time: bool,
}

/// The Stop that an outcome must belong to, with everything it has seen.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CompletedStop<'a> {
    pub op_key: &'a str,
    pub turn: u64,
    pub generation: u64,
    pub received_at: u64,
    pub dispatched_at: Option<u64>,
    pub observed_at: Option<u64>,
}

// Rule — The outcome of a Stop must name its own operation, turn and runtime, and a cutoff after everything that the Stop has seen.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures stop_outcome_rule(outcome, stop, holds)))]
pub fn stop_outcome_holds(outcome: StopOutcome<'_>, stop: CompletedStop<'_>) -> bool {
    let named = match outcome.op_key {
        Some(op_key) => op_key == stop.op_key,
        None => false,
    };
    named
        && outcome.fence > 0
        && outcome.cutoff > stop.received_at
        && match stop.dispatched_at {
            Some(dispatched) => outcome.cutoff > dispatched,
            None => true,
        }
        && match stop.observed_at {
            Some(observed) => outcome.cutoff > observed,
            None => true,
        }
        && outcome.turn == stop.turn
        && outcome.generation == stop.generation
        && outcome.readable_time
}

/// A stored Stop that is asked whether it requested the end of a turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredStop<'a> {
    pub command_id: &'a str,
    pub agent_created_at: &'a str,
    pub in_progress: bool,
    pub own_response: bool,
    /// The person who owns the Stop; an organization is no person.
    pub person: Option<&'a str>,
    pub settled: bool,
    pub parked: bool,
    pub rechecked: bool,
    pub sequence: u64,
    pub fenced_at: &'a str,
    pub turn: u64,
    pub generation: u64,
    pub receipt_generation: u64,
}

/// The Agent and its last operation when a stale turn is examined.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentOperation<'a> {
    pub requested_id: &'a str,
    pub agent_owner: &'a str,
    pub agent_created_at: &'a str,
    pub interrupt: bool,
    pub confirmed: bool,
    pub sequence: u64,
    pub fenced_at: &'a str,
    pub turn: u64,
    pub generation: u64,
}

// Rule — A Stop requested the end of a turn only when it is the open Stop of the person who owns this Agent, and the last operation of the Agent is the confirmed write of this very Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(requested => ensures requested_stop_rule(stop, operation, requested)))]
pub fn stop_was_requested(stop: StoredStop<'_>, operation: AgentOperation<'_>) -> bool {
    let open =
        stop.in_progress && !stop.settled && !stop.parked && !stop.rechecked && stop.own_response;
    let own = match stop.person {
        Some(person) => person == operation.agent_owner,
        None => false,
    };
    let same_agent = own && stop.agent_created_at == operation.agent_created_at;
    let same_runtime =
        stop.generation == operation.generation && stop.receipt_generation == operation.generation;
    open && same_agent
        && stop.command_id == operation.requested_id
        && operation.interrupt
        && operation.confirmed
        && stop.sequence == operation.sequence
        && stop.fenced_at == operation.fenced_at
        && stop.turn == operation.turn
        && same_runtime
}

/// The Agent, runtime and turn that a Stop was sent to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StopTarget<'a> {
    pub agent_created_at: &'a str,
    pub generation: u64,
    pub turn: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CurrentTarget<'a> {
    pub agent_created_at: &'a str,
    pub live: bool,
    pub generation: Option<u64>,
    pub turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetState {
    RuntimeReplaced,
    TurnChanged,
    Held,
}

// Rule — A Stop has lost its target when the Agent is another one, has ended or runs in another runtime. Only then a changed turn is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures stop_target_rule(target, current, state)))]
pub fn target_state(target: StopTarget<'_>, current: CurrentTarget<'_>) -> TargetState {
    let same_runtime = match current.generation {
        Some(generation) => generation == target.generation,
        None => false,
    };
    let same_turn = match current.turn {
        Some(turn) => turn == target.turn,
        None => false,
    };
    if target.agent_created_at != current.agent_created_at || !current.live || !same_runtime {
        TargetState::RuntimeReplaced
    } else if !same_turn {
        TargetState::TurnChanged
    } else {
        TargetState::Held
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseState {
    Running,
    Settled,
    Corrupt,
}

// Rule — The response of a held target must have been sent to the runtime of the Stop. The Stop has lost it only when that response has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures stop_response_rule(sent_to, generation, ended, state)))]
pub fn response_state(sent_to: Option<u64>, generation: u64, ended: bool) -> ResponseState {
    match sent_to {
        Some(sent_to) if sent_to == generation => {
            if ended {
                ResponseState::Settled
            } else {
                ResponseState::Running
            }
        }
        _ => ResponseState::Corrupt,
    }
}
