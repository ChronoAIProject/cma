//! Preserve the staged settings reads for newly admitted operations.

use crate::admission::AdmissionCeilings;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fresh_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreshControlPlan {
    Allow,
    Paused,
    ReadCeilings,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures fresh_control_plan_rule(control_open, creates_home, plan)))]
pub fn fresh_control_plan(control_open: Option<bool>, creates_home: bool) -> FreshControlPlan {
    if let Some(open) = control_open {
        if !open {
            return FreshControlPlan::Paused;
        }
        if creates_home {
            return FreshControlPlan::ReadCeilings;
        }
    }
    FreshControlPlan::Allow
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreshHomeCapacity {
    Unlimited,
    Unreadable,
    Bounded { limit: u32, reserve: u32 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures fresh_home_capacity_rule(ceilings, deployment, plan)))]
pub fn fresh_home_capacity(
    ceilings: &Result<AdmissionCeilings, ()>,
    deployment: u16,
) -> FreshHomeCapacity {
    let Ok(ceilings) = ceilings else {
        return FreshHomeCapacity::Unreadable;
    };
    match ceilings.effective_retained_homes(deployment) {
        None => FreshHomeCapacity::Unlimited,
        Some(limit) => FreshHomeCapacity::Bounded {
            limit,
            reserve: ceilings.existing_reserve.retained_homes.unwrap_or(0),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreshHomePlan {
    Allow,
    Refuse,
    CheckRoom { limit: u32, reserve: u32 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures fresh_home_activation_rule(capacity, active, plan)))]
pub fn fresh_home_after_activation(capacity: FreshHomeCapacity, active: bool) -> FreshHomePlan {
    if !active {
        return FreshHomePlan::Allow;
    }
    match capacity {
        FreshHomeCapacity::Unlimited => FreshHomePlan::Allow,
        FreshHomeCapacity::Unreadable => FreshHomePlan::Refuse,
        FreshHomeCapacity::Bounded { limit, reserve } => {
            FreshHomePlan::CheckRoom { limit, reserve }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FreshHomeRoom {
    Available,
    Full,
    Unreadable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures fresh_room_available_rule(room, available)))]
pub fn fresh_room_available(room: FreshHomeRoom) -> bool {
    matches!(room, FreshHomeRoom::Available)
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures fresh_home_needs_activation_rule(capacity, read)))]
pub fn fresh_home_needs_activation(capacity: FreshHomeCapacity) -> bool {
    !matches!(capacity, FreshHomeCapacity::Unlimited)
}
