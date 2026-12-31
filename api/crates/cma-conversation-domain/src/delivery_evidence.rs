//! What the log rows after a dispatch prove about the delivery and the outcome of a command.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delivery_evidence_spec.rs");

/// How far the write of a dispatched command got.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryStage {
    /// The dispatch is recorded and nothing else is known.
    Fenced,
    Written,
    Observed,
    /// The write never reached the runtime.
    NotWritten,
    /// Nobody knows whether the write reached the runtime.
    Uncertain,
    /// The runtime went away before the write was settled.
    RuntimeLost,
}

/// The outcome of a command that its log shows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidentOutcome {
    Open,
    Completed,
    Failed,
    Cancelled,
}

/// What a new delivery stage does to the outcome.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryEffect {
    Nothing,
    Completes,
    Fails,
    WaitsForAction,
    Resumes,
}

/// How a new outcome meets the held one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeStep {
    Keep,
    Take,
    Refuse,
}

/// Every condition of an interrupt whose turn ended before the write was settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndedInterrupt {
    /// The open operation of the Agent is this interrupt with the same position, turn, generation and delivery.
    pub same_operation: bool,
    /// The command targets that turn, is in progress and has no failure.
    pub command_open: bool,
    /// The receipt shows the dispatch or the same delivery.
    pub same_delivery: bool,
    /// The lease belongs to this dispatch.
    pub own_lease: bool,
    /// The Agent is ready, has no active turn and still has the same generation.
    pub agent_idle: bool,
    /// The log ends in the turn of the interrupt and shows no outcome.
    pub outcome_open: bool,
}

// Rule — A turn row names its own position. The row of the dispatched turn of a message also names the command.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    ensures evident_turn_rule(sequence, named, dispatched, message, same_origin, own),
))]
pub fn evident_turn(
    sequence: u64,
    named: u64,
    dispatched: u64,
    message: bool,
    same_origin: bool,
) -> Option<bool> {
    if named != sequence {
        return None;
    }
    if named != dispatched {
        return Some(false);
    }
    if message && !same_origin {
        return None;
    }
    Some(true)
}

// Rule — The dispatch row has the recorded time and fences this command. A control also needs its target turn before it.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures evident_fence_rule(same_time, fences, message, turn, dispatched, valid),
))]
pub fn valid_evident_fence(
    same_time: bool,
    fences: bool,
    message: bool,
    turn: Option<u64>,
    dispatched: u64,
) -> bool {
    let in_turn = match turn {
        Some(turn) => turn == dispatched,
        None => false,
    };
    same_time && fences && (message || in_turn)
}

// Rule — A dispatch may reach any later stage, and an uncertain one every settled stage. A written one can only become observed. All other stages are final.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures delivery_step_rule(from, to, allowed),
))]
pub fn delivery_may_become(from: DeliveryStage, to: DeliveryStage) -> bool {
    matches!(
        (from, to),
        (DeliveryStage::Fenced, _)
            | (
                DeliveryStage::Uncertain,
                DeliveryStage::Written
                    | DeliveryStage::Observed
                    | DeliveryStage::NotWritten
                    | DeliveryStage::Uncertain
                    | DeliveryStage::RuntimeLost
            )
            | (
                DeliveryStage::Written,
                DeliveryStage::Written | DeliveryStage::Observed
            )
            | (DeliveryStage::Observed, DeliveryStage::Observed)
            | (DeliveryStage::NotWritten, DeliveryStage::NotWritten)
            | (DeliveryStage::RuntimeLost, DeliveryStage::RuntimeLost)
    )
}

// Rule — A write completes a control. A missing write or a lost runtime fails every command. An open first message waits while its write is uncertain and resumes after the write, unless an approval is open.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures delivery_effect_rule(stage, message, open_first, approvals, effect),
))]
pub fn delivery_effect(
    stage: DeliveryStage,
    message: bool,
    open_first: bool,
    approvals: bool,
) -> DeliveryEffect {
    match stage {
        DeliveryStage::Fenced => DeliveryEffect::Nothing,
        DeliveryStage::NotWritten | DeliveryStage::RuntimeLost => DeliveryEffect::Fails,
        DeliveryStage::Uncertain if open_first => DeliveryEffect::WaitsForAction,
        DeliveryStage::Uncertain => DeliveryEffect::Nothing,
        DeliveryStage::Written | DeliveryStage::Observed => {
            if !message {
                DeliveryEffect::Completes
            } else if open_first && !approvals {
                DeliveryEffect::Resumes
            } else {
                DeliveryEffect::Nothing
            }
        }
    }
}

// Rule — An outcome is final, except that a lost runtime stays stronger than a cancellation in either order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures outcome_step_rule(held, held_lost, next, next_lost, step),
))]
pub fn outcome_step(
    held: EvidentOutcome,
    held_lost: bool,
    next: EvidentOutcome,
    next_lost: bool,
) -> OutcomeStep {
    match (held, next) {
        (EvidentOutcome::Open, _)
        | (EvidentOutcome::Completed, EvidentOutcome::Completed)
        | (EvidentOutcome::Failed, EvidentOutcome::Failed)
        | (EvidentOutcome::Cancelled, EvidentOutcome::Cancelled) => OutcomeStep::Take,
        (EvidentOutcome::Failed, EvidentOutcome::Cancelled) if held_lost => OutcomeStep::Keep,
        (EvidentOutcome::Cancelled, EvidentOutcome::Failed) if next_lost => OutcomeStep::Take,
        _ => OutcomeStep::Refuse,
    }
}

// Rule — An interrupt missed its turn when that turn is the running one and ends while the write is confirmed, only fenced or uncertain.
#[cfg_attr(verus_keep_ghost, verus_spec(missed =>
    ensures missed_turn_rule(interrupt, ended, dispatched, running, stage, missed),
))]
pub fn interrupt_missed_turn(
    interrupt: bool,
    ended: u64,
    dispatched: u64,
    running: Option<u64>,
    stage: DeliveryStage,
) -> bool {
    let in_turn = match running {
        Some(running) => running == ended,
        None => false,
    };
    interrupt
        && ended == dispatched
        && in_turn
        && matches!(
            stage,
            DeliveryStage::Written | DeliveryStage::Fenced | DeliveryStage::Uncertain
        )
}

// Rule — A failure defers the source only directly after the row that rules out the write, at the same time and with the expected detail.
#[cfg_attr(verus_keep_ghost, verus_spec(deferred =>
    ensures deferred_source_rule(deferral, stage, marker, sequence, same_detail, deferred),
))]
pub fn source_was_deferred(
    deferral: bool,
    stage: DeliveryStage,
    marker: Option<(u64, bool)>,
    sequence: u64,
    same_detail: bool,
) -> bool {
    let follows = match marker {
        Some((marked, same_time)) => marked.checked_add(1) == Some(sequence) && same_time,
        None => false,
    };
    deferral && matches!(stage, DeliveryStage::NotWritten) && follows && same_detail
}

// Rule — A confirmed interrupt is known to have missed when its turn completed, is no longer active and the receipt is complete.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    ensures proved_miss_rule(turn_completed, stage, active, dispatched, receipt_completed, proved),
))]
pub fn proves_missed_interrupt(
    turn_completed: bool,
    stage: DeliveryStage,
    active: Option<u64>,
    dispatched: u64,
    receipt_completed: bool,
) -> bool {
    let still_active = match active {
        Some(active) => active == dispatched,
        None => false,
    };
    turn_completed && matches!(stage, DeliveryStage::Written) && !still_active && receipt_completed
}

// Rule — An expired dispatch of an interrupt can no longer write when its turn ended, the Agent is idle and every record still names that dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(ended =>
    ensures expired_interrupt_rule(state, now, expires, ended),
))]
pub fn expired_interrupt_ended(state: EndedInterrupt, now: u64, expires: u64) -> bool {
    state.same_operation
        && state.command_open
        && state.same_delivery
        && state.own_lease
        && state.agent_idle
        && state.outcome_open
        && now >= expires
}

// Rule — The runtime of a dispatch is lost when the Agent has ended or runs another generation.
#[cfg_attr(verus_keep_ghost, verus_spec(lost =>
    ensures dispatch_runtime_rule(live, generation, dispatched, lost),
))]
pub fn dispatch_runtime_is_lost(live: bool, generation: Option<u64>, dispatched: u64) -> bool {
    match generation {
        Some(generation) => !live || generation != dispatched,
        None => true,
    }
}

// Rule — A command gives up its lease when it has an outcome or when its write is known to have arrived.
#[cfg_attr(verus_keep_ghost, verus_spec(releases =>
    ensures released_lease_rule(ended, stage, releases),
))]
pub fn releases_command_lease(ended: bool, stage: DeliveryStage) -> bool {
    ended || matches!(stage, DeliveryStage::Written | DeliveryStage::Observed)
}
