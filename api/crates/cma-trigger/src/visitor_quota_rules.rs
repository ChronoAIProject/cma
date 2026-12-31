//! Daily quota decisions over the original Launch authority and stored counts.

use crate::rules::WorkerLaunchAuthority;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("visitor_quota_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SECONDS_PER_DAY: u64 = 86_400;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct VisitorQuotaDay {
    pub day: u64,
    pub start: u64,
    pub reset: u64,
    pub expires: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum VisitorChargeDecision {
    Corrupt,
    AtLimit,
    Charge { next: u32, exists: bool },
}

// Rule — Only a Launch with retained visitor authority counts against the daily quota.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures visitor_quota_required_result(authority, required)))]
pub fn visitor_quota_required(authority: WorkerLaunchAuthority) -> bool {
    matches!(authority, WorkerLaunchAuthority::Visitor)
}

// Rule — A missing row counts as zero. A retained count must fit the public counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visitor_quota_counter_result(observed, result)))]
pub fn visitor_quota_counter(observed: Option<i64>) -> Option<u32> {
    match observed {
        None => Some(0),
        Some(used) if 0 <= used && used <= u32::MAX as i64 => Some(used as u32),
        Some(_) => None,
    }
}

// Rule — Use the UTC day containing the timestamp, reset at next midnight and expire
// one day later. Refuse if the complete window cannot be represented.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visitor_quota_day_result(timestamp, result)))]
pub fn visitor_quota_day(timestamp: u64) -> Option<VisitorQuotaDay> {
    let day = timestamp / SECONDS_PER_DAY;
    let start = day * SECONDS_PER_DAY;
    let reset = start.checked_add(SECONDS_PER_DAY)?;
    let expires = reset.checked_add(SECONDS_PER_DAY)?;
    Some(VisitorQuotaDay {
        day,
        start,
        reset,
        expires,
    })
}

// Rule — A negative retained count is corrupt. Seed from the greater of the old
// count and the census, refuse at the limit, and charge once to the original row state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visitor_charge_result_spec(observed, census, limit, result)))]
pub fn visitor_charge_result(
    observed: Option<i64>,
    census: u64,
    limit: u32,
) -> VisitorChargeDecision {
    let (used, exists) = match observed {
        Some(stored) if stored < 0 => return VisitorChargeDecision::Corrupt,
        Some(stored) => ((stored as u64).max(census), true),
        None => (census, false),
    };
    if used >= u64::from(limit) {
        VisitorChargeDecision::AtLimit
    } else {
        VisitorChargeDecision::Charge {
            next: (used + 1) as u32,
            exists,
        }
    }
}
