//! Rollback policy for an interrupted Restart.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_rollback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackFence {
    Current,
    Superseded,
    Stale,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RollbackFacts<'a, P, S> {
    pub fence: Option<RollbackFence>,
    pub owner_fenced: bool,
    pub current: Option<bool>,
    pub confirmed: Option<&'a P>,
    pub lineage_fenced: bool,
    pub stopped: Option<&'a S>,
    pub written: Option<bool>,
    pub event_written: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RollbackStep<'a, P, S> {
    Fence,
    FenceOwner,
    ReadAgent,
    ConfirmStop,
    FenceParents,
    Prepare(&'a P),
    Write(&'a S),
    AppendEvent,
    Settled(&'a S),
    Stale,
    Superseded,
}

// Rule — A current writer must fence its owner, confirm the exact Stop and fence lineage before writing. Only a matched write may append the terminal event.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_rollback_step_rule(facts, step)))]
pub fn rollback_step<'a, P, S>(facts: &RollbackFacts<'a, P, S>) -> RollbackStep<'a, P, S> {
    match facts.fence {
        None => return RollbackStep::Fence,
        Some(RollbackFence::Stale) => return RollbackStep::Stale,
        Some(RollbackFence::Superseded) => return RollbackStep::Superseded,
        Some(RollbackFence::Current) => {}
    }
    if !facts.owner_fenced {
        return RollbackStep::FenceOwner;
    }
    match facts.current {
        None => return RollbackStep::ReadAgent,
        Some(false) => return RollbackStep::Superseded,
        Some(true) => {}
    }
    let Some(receipt) = facts.confirmed else {
        return RollbackStep::ConfirmStop;
    };
    if !facts.lineage_fenced {
        return RollbackStep::FenceParents;
    }
    let Some(stopped) = facts.stopped else {
        return RollbackStep::Prepare(receipt);
    };
    match facts.written {
        None => RollbackStep::Write(stopped),
        Some(false) => RollbackStep::Superseded,
        Some(true) if !facts.event_written => RollbackStep::AppendEvent,
        Some(true) => RollbackStep::Settled(stopped),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackCause {
    Deadline,
    EffectRefused,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackPhase {
    Executing,
    FencingRollback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackReservation {
    Deadline,
    Live,
    Resume,
    Refuse,
}

// Rule — A new reservation needs an executing Restart and an admitted cause. A resumed rollback carries no new cause.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures restart_reservation_rule(restart, phase, cause, plan)
))]
pub fn rollback_reservation(
    restart: bool,
    phase: RollbackPhase,
    cause: Option<RollbackCause>,
) -> RollbackReservation {
    if !restart {
        return RollbackReservation::Refuse;
    }
    match (phase, cause) {
        (RollbackPhase::Executing, Some(RollbackCause::Deadline)) => RollbackReservation::Deadline,
        (RollbackPhase::Executing, Some(RollbackCause::EffectRefused)) => RollbackReservation::Live,
        (RollbackPhase::FencingRollback, None) => RollbackReservation::Resume,
        _ => RollbackReservation::Refuse,
    }
}
