//! Credit Interrupt transitions from a durable attempt and an exact source read.

use super::{CreditStopAction, CreditStopTarget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interrupt_reservation_spec.rs");

// Rule — Existing reservation ownership requires the exact payer and every coordinate of the requested target.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures credit_interrupt_saved_target_rule(saved, requested, payer, owner, matched)))]
pub fn credit_interrupt_saved_target_matches(
    saved: &CreditStopTarget,
    requested: &CreditStopTarget,
    payer: &str,
    owner: &str,
) -> bool {
    if payer != owner
        || saved.sandbox.0.as_str() != requested.sandbox.0.as_str()
        || saved.sandbox_created_at.as_str() != requested.sandbox_created_at.as_str()
        || saved.runtime_generation != requested.runtime_generation
    {
        return false;
    }
    match (&saved.action, &requested.action) {
        (CreditStopAction::Pause, CreditStopAction::Pause) => true,
        (
            CreditStopAction::Interrupt {
                agent,
                agent_created_at,
                agent_runtime_generation,
                turn,
            },
            CreditStopAction::Interrupt {
                agent: expected,
                agent_created_at: birth,
                agent_runtime_generation: generation,
                turn: sequence,
            },
        ) => {
            agent.0.as_str() == expected.0.as_str()
                && agent_created_at.as_str() == birth.as_str()
                && *agent_runtime_generation == *generation
                && *turn == *sequence
        }
        _ => false,
    }
}

// Rule — If an ownership sidecar exists, only its affirmative personal custody result permits reservation lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures credit_interrupt_personal_policy_rule(personal, allowed)))]
pub fn credit_interrupt_personal_policy<E>(personal: Option<Result<bool, E>>) -> bool {
    matches!(personal, None | Some(Ok(true)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreditInterruptApplyResult {
    Existing,
    NotAdmitted,
    Missing,
    MissingAfterOutputAdvance,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditInterruptApplyEffect {
    StagedPending,
    StandingUnconfirmed,
    Corrupt,
}

// Rule — Only a successful reservation stages Pending. An unconfirmed standing read stages no write.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures credit_interrupt_apply_rule(result, effect)))]
pub fn credit_interrupt_apply_effect(
    result: CreditInterruptApplyResult,
) -> CreditInterruptApplyEffect {
    match result {
        CreditInterruptApplyResult::Existing => CreditInterruptApplyEffect::StagedPending,
        CreditInterruptApplyResult::NotAdmitted => CreditInterruptApplyEffect::StandingUnconfirmed,
        CreditInterruptApplyResult::Missing
        | CreditInterruptApplyResult::MissingAfterOutputAdvance => {
            CreditInterruptApplyEffect::Corrupt
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreditInterruptAttempt<R, S> {
    pub completed: bool,
    pub undispatched_refusal: bool,
    pub attempt: u64,
    pub receipt: R,
    pub source: S,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreditInterruptReservationStep<R, S> {
    Replay(R),
    Reserve { attempt: u64, source: Option<S> },
    Pending,
    AttemptExhausted,
}

// Rule — Use the immutable completed attempt or a bounded, unique successor of a qualified undispatched refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures credit_interrupt_attempt_rule(current, step)))]
pub fn credit_interrupt_reservation_step<R, S>(
    current: Option<CreditInterruptAttempt<R, S>>,
) -> CreditInterruptReservationStep<R, S> {
    let Some(current) = current else {
        return CreditInterruptReservationStep::Reserve {
            attempt: 0,
            source: None,
        };
    };
    if current.completed {
        CreditInterruptReservationStep::Replay(current.receipt)
    } else if !current.undispatched_refusal {
        CreditInterruptReservationStep::Pending
    } else if current.attempt >= i64::MAX as u64 {
        CreditInterruptReservationStep::AttemptExhausted
    } else {
        CreditInterruptReservationStep::Reserve {
            attempt: current.attempt + 1,
            source: Some(current.source),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditInterruptSourceCount {
    Missing,
    Single,
    Conflicting,
}

// Rule — No source can only wait. More than one source for the same exact turn conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures credit_interrupt_source_count_rule(count, route)))]
pub fn credit_interrupt_source_count(count: usize) -> CreditInterruptSourceCount {
    match count {
        0 => CreditInterruptSourceCount::Missing,
        1 => CreditInterruptSourceCount::Single,
        _ => CreditInterruptSourceCount::Conflicting,
    }
}

// Rule — An existing control's replacement must name the original response command and response identity.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures credit_interrupt_source_rule(saved, command, response, matches)))]
pub fn credit_interrupt_source_matches(
    saved: Option<(&str, &str)>,
    command: &str,
    response: &str,
) -> bool {
    match saved {
        None => true,
        Some((original_command, original_response)) => {
            original_command == command && original_response == response
        }
    }
}
