//! Keep Launch reservation and release decisions on the retained inputs.

use crate::fresh_admission_rules::FreshHomeCapacity;
use crate::home_room_rules::HomeActivation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_home_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchHomeReservation<E> {
    Skip,
    Refused,
    Driver(E),
    ReusedReceipt {
        state: &'static str,
    },
    NewReceipt {
        limit: u32,
        reserve: u32,
        state: &'static str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures launch_home_reservation_rule(capacity, activation, reused, plan)))]
pub fn launch_home_reservation<E>(
    capacity: FreshHomeCapacity,
    activation: HomeActivation<E>,
    reused: bool,
) -> LaunchHomeReservation<E> {
    match activation {
        HomeActivation::Driver(error) => return LaunchHomeReservation::Driver(error),
        HomeActivation::Unreadable => return LaunchHomeReservation::Refused,
        HomeActivation::Readable(false) => return LaunchHomeReservation::Skip,
        HomeActivation::Readable(true) => {}
    }
    match capacity {
        FreshHomeCapacity::Unlimited => LaunchHomeReservation::Skip,
        FreshHomeCapacity::Unreadable => LaunchHomeReservation::Refused,
        FreshHomeCapacity::Bounded { .. } if reused => {
            LaunchHomeReservation::ReusedReceipt { state: "reused" }
        }
        FreshHomeCapacity::Bounded { limit, reserve } => LaunchHomeReservation::NewReceipt {
            limit,
            reserve,
            state: "reserved",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures launch_home_read_receipt_rule(terminal, reused, read)))]
pub fn launch_home_read_receipt(terminal: bool, reused: bool) -> bool {
    terminal || reused
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchHomeRelease<'a> {
    Skip,
    Refused,
    Update {
        state: &'a str,
        next: &'static str,
        decrement_pending: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures launch_home_release_rule(owner, retained_owner, state, terminal, plan)))]
pub fn launch_home_release<'a>(
    owner: &str,
    retained_owner: Option<&str>,
    state: Option<&'a str>,
    terminal: bool,
) -> LaunchHomeRelease<'a> {
    if !matches!(retained_owner, Some(value) if value == owner) {
        return LaunchHomeRelease::Refused;
    }
    let Some(state) = state else {
        return LaunchHomeRelease::Refused;
    };
    if state == "consumed" || state == "released" || (state == "reused" && !terminal) {
        return LaunchHomeRelease::Skip;
    }
    let reserved = state == "reserved";
    if !reserved && state != "reused" {
        return LaunchHomeRelease::Refused;
    }
    LaunchHomeRelease::Update {
        state,
        next: if terminal { "released" } else { "reused" },
        decrement_pending: reserved,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PendingHomeField {
    Missing,
    Integer(i64),
    InvalidType,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PendingHomeError {
    InvalidType,
    Negative,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decoded => ensures pending_home_field_rule(field, decoded)))]
pub fn pending_home_field(field: PendingHomeField) -> Result<u64, PendingHomeError> {
    match field {
        PendingHomeField::Missing => Ok(0),
        PendingHomeField::Integer(count) if count >= 0 => Ok(count as u64),
        PendingHomeField::Integer(_) => Err(PendingHomeError::Negative),
        PendingHomeField::InvalidType => Err(PendingHomeError::InvalidType),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(decrement => ensures launch_home_can_decrement_rule(pending, decrement)))]
pub fn launch_home_can_decrement(pending: u64) -> bool {
    pending > 0
}
