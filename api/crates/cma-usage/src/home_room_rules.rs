//! Preserve the bounded reads and refusal order of the home-capacity precheck.

use crate::fresh_admission_rules::{FreshHomeCapacity, FreshHomeRoom};
use cma_types::admission::CapacityKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_room_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeRoomRead {
    Full,
    Unreadable,
    Count(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures home_cohort_read_rule(reserve, read)))]
pub fn home_cohort_read(reserve: u32) -> bool {
    reserve > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeRoomFence {
    Full,
    Read(u32),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures home_room_fence_rule(limit, reserve, public, step)))]
pub fn home_room_fence(limit: u32, reserve: u32, public: bool) -> HomeRoomFence {
    let effective = if public {
        limit.saturating_sub(reserve)
    } else {
        limit
    };
    if effective == 0 {
        HomeRoomFence::Full
    } else {
        HomeRoomFence::Read(effective)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures home_room_read_rule(limit, pending, read)))]
pub fn home_room_read(limit: u32, pending: Result<u64, ()>) -> HomeRoomRead {
    if limit == 0 {
        return HomeRoomRead::Full;
    }
    let Ok(pending) = pending else {
        return HomeRoomRead::Unreadable;
    };
    let available = u64::from(limit).saturating_sub(pending);
    if available == 0 {
        HomeRoomRead::Full
    } else {
        HomeRoomRead::Count(available)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(room => ensures home_room_count_rule(live, available, room)))]
pub fn home_room_count(live: u64, available: u64) -> FreshHomeRoom {
    if live >= available {
        FreshHomeRoom::Full
    } else {
        FreshHomeRoom::Available
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures home_room_precheck_rule(room, refusal)))]
pub fn home_room_precheck(room: FreshHomeRoom) -> Option<CapacityKind> {
    if matches!(room, FreshHomeRoom::Full) {
        Some(CapacityKind::RetainedHomes)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures home_precheck_settings_rule(readable, read)))]
pub fn home_precheck_settings(readable: Option<bool>) -> bool {
    matches!(readable, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures home_precheck_bound_rule(capacity, bound)))]
pub fn home_precheck_bound(capacity: FreshHomeCapacity) -> Option<(u32, u32)> {
    match capacity {
        FreshHomeCapacity::Bounded { limit, reserve } => Some((limit, reserve)),
        FreshHomeCapacity::Unlimited | FreshHomeCapacity::Unreadable => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeActivation<E> {
    Readable(bool),
    Unreadable,
    Driver(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_precheck_activation_rule(activation, result)))]
pub fn home_precheck_activation<E>(activation: HomeActivation<E>) -> Result<bool, E> {
    match activation {
        HomeActivation::Readable(active) => Ok(active),
        HomeActivation::Unreadable => Ok(false),
        HomeActivation::Driver(error) => Err(error),
    }
}
