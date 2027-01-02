//! Advisory capacity counts and their exact query bounds.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_count_rules_spec.rs");

/// A bounded observation is a lower bound when the count reaches its bound.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CapacityCount {
    pub observed: u64,
    pub bound: u64,
    pub saturated: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures admission_count_bound_rule(limit, bound)))]
pub fn admission_count_bound(limit: u32) -> u64 {
    u64::from(limit).max(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures admission_capacity_count_rule(observed, limit, &count)))]
pub fn admission_capacity_count(observed: u64, limit: u32) -> CapacityCount {
    let bound = admission_count_bound(limit);
    CapacityCount {
        observed,
        bound,
        saturated: observed >= bound,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures admission_registration_count_rule(retained, limit, &count)))]
pub fn admission_registration_count(retained: Option<u64>, limit: u32) -> CapacityCount {
    let observed = retained.unwrap_or(0).min(admission_count_bound(limit));
    admission_capacity_count(observed, limit)
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures admission_retained_count_rule(live, pending, limit, &count)))]
pub fn admission_retained_count(live: u64, pending: u64, limit: u32) -> CapacityCount {
    let observed = live.saturating_add(pending).min(admission_count_bound(limit));
    admission_capacity_count(observed, limit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapacityRead {
    PendingFence,
    PendingCensus,
    Registrations(u32),
    RetainedHomes(u32),
    ActiveSessions(u32),
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures admission_read_plan_rule(
    ready, registrations, retained_homes, active_sessions, plan@
)))]
pub fn admission_read_plan(
    ready: bool,
    registrations: Option<u32>,
    retained_homes: Option<u32>,
    active_sessions: Option<u32>,
) -> [CapacityRead; 5] {
    [
        CapacityRead::PendingFence,
        if ready { CapacityRead::PendingCensus } else { CapacityRead::Skip },
        match registrations {
            Some(limit) => CapacityRead::Registrations(limit),
            None => CapacityRead::Skip,
        },
        match retained_homes {
            Some(limit) => CapacityRead::RetainedHomes(limit),
            None => CapacityRead::Skip,
        },
        match active_sessions {
            Some(limit) => CapacityRead::ActiveSessions(limit),
            None => CapacityRead::Skip,
        },
    ]
}
