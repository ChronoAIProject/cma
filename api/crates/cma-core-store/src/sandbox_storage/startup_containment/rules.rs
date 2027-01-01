//! When a damaged reservation is held.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Why a reservation was not read. A damaged document and a lost store both carry only a message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReservationFailure<'a, E> {
    Corrupt(&'a str),
    Unavailable(&'a str),
    Other(E),
}

/// Rule — A reservation is held only when containment is on and its document is damaged. Every other error goes to the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures reservation_held_rule(containment, failure, held)))]
pub fn reservation_held<E>(containment: bool, failure: ReservationFailure<'_, E>) -> bool {
    containment && matches!(failure, ReservationFailure::Corrupt(_))
}

/// Rule — The legacy warm row stays live through preparation, installation, readiness and retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(states => ensures legacy_warm_states_rule(states)))]
pub fn legacy_warm_states() -> [&'static str; 4] {
    ["preparing", "installing", "ready", "retiring"]
}
