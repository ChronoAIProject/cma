//! Credit Interrupt transitions from a durable attempt and an exact source read.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interrupt_reservation_spec.rs");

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
        return CreditInterruptReservationStep::Reserve { attempt: 0, source: None };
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
