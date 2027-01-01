//! Select the exact catalog and owner boundary for the Account erasure fence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("barrier_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ErasureFencePlan<'a> {
    pub collections: [&'static str; 5],
    pub owner_field: &'static str,
    pub owner_expression: &'static str,
    pub owner_type: &'static str,
    pub collation: &'static str,
    pub cohort: &'a [&'a str],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_fence_plan_rule(cohort@, result),
))]
pub fn erasure_fence_plan<'a>(cohort: &'a [&'a str]) -> ErasureFencePlan<'a> {
    ErasureFencePlan {
        collections: [
            "agent_profiles",
            "workspace_profiles",
            "sandbox_profiles",
            "trigger_definitions",
            "trigger_definition_revisions",
        ],
        owner_field: "owner",
        owner_expression: "$owner",
        owner_type: "string",
        collation: "simple",
        cohort,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainStart {
    Complete,
    Install,
    Observe,
}

/// Decide how to use the retained cursor after the live qualification checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_start_rule(complete, has_deadline, result)))]
pub fn drain_start(complete: bool, has_deadline: bool) -> DrainStart {
    if complete {
        DrainStart::Complete
    } else if has_deadline {
        DrainStart::Observe
    } else {
        DrainStart::Install
    }
}

/// Use the server time observed after all initial fence writes were acknowledged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_deadline_rule(now, seconds, result)))]
pub fn drain_deadline(now: i64, seconds: u64) -> Option<i64> {
    if seconds > (i64::MAX / 1000) as u64 {
        return None;
    }
    let millis = seconds as i64 * 1000;
    if now > i64::MAX - millis {
        None
    } else {
        Some(now + millis)
    }
}

/// Carry the server observation through the inclusive elapsed-deadline gate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_observation_rule(deadline, now, result)))]
pub fn drain_observation(deadline: Option<i64>, now: i64) -> Option<i64> {
    if matches!(deadline, Some(until) if now < until) {
        None
    } else {
        Some(now)
    }
}

/// Keep that observation only when the second fence write changed no rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_reinstall_rule(observed, modified, result)))]
pub fn drain_reinstall(observed: i64, modified: u64) -> Option<i64> {
    if modified == 0 {
        Some(observed)
    } else {
        None
    }
}
