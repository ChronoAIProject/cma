//! Record decisions shared by Guild admission and the command ledger.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("grant_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GrantBinding<'a> {
    pub owner: &'a str,
    pub workspace: &'a str,
    pub share: &'a str,
    pub agent: &'a str,
    pub version: u64,
}

// Rule — Only the exact active share to which the grant was bound is covered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_binding_result(grant, share, share_active, result)))]
pub fn binding_matches(
    grant: GrantBinding<'_>,
    share: GrantBinding<'_>,
    share_active: bool,
) -> bool {
    share_active
        && grant.owner == share.owner
        && grant.workspace == share.workspace
        && grant.share == share.share
        && grant.agent == share.agent
        && grant.version == share.version
}

// Rule — A question may finish under an active grant without an end or a grant ended solely for exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_question_state_result(active, exhausted_end, result)))]
pub fn question_state(active: bool, exhausted_end: Option<bool>) -> bool {
    matches!((active, exhausted_end), (true, None) | (false, Some(true)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartGate {
    NotCovered,
    Expired,
    TotalLimitReached,
    Continue,
}

// Rule — Coverage is required before time validity, which is required before counting against the total limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_start_gate_result(covered, expired, used_total, total_limit, result)))]
pub fn start_gate(covered: bool, expired: bool, used_total: u64, total_limit: u32) -> StartGate {
    if !covered {
        StartGate::NotCovered
    } else if expired {
        StartGate::Expired
    } else if used_total >= u64::from(total_limit) {
        StartGate::TotalLimitReached
    } else {
        StartGate::Continue
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountStart {
    DailyLimitReached,
    Counted { total: u64, daily: u64 },
}

// Rule — After the total gate allows a start, enforce the daily limit and increment both counters exactly once.
// Called by GuildLaunchGrant::started only after start_gate returned Continue for the same total and limit.
#[cfg_attr(verus_keep_ghost, verus_spec(
    result => requires used_total < total_limit,
    ensures grant_count_result(used_total, used_today, daily_limit, result),
))]
pub fn count_start(
    used_total: u64,
    used_today: u64,
    #[allow(unused_variables)] total_limit: u32,
    daily_limit: u32,
) -> CountStart {
    if used_today >= u64::from(daily_limit) {
        CountStart::DailyLimitReached
    } else {
        CountStart::Counted {
            total: used_total + 1,
            daily: used_today + 1,
        }
    }
}

// Rule — A count from an earlier UTC day does not count towards the current day.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_usage_day_result(stored_day, current_day, used_today, result)))]
pub fn usage_today(stored_day: &str, current_day: &str, used_today: u64) -> u64 {
    if stored_day == current_day {
        used_today
    } else {
        0
    }
}
