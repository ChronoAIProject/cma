//! Qualification for the Agent log preparation scheduler.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_log_fleet_policy_spec.rs");

// Rule — A prepared bucket belongs to an enabled percentage only when it lies strictly below it.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures fleet_bucket_selected_rule(prefix, percent, selected)))]
pub fn fleet_bucket_selected(prefix: u64, percent: u8) -> bool {
    prefix % 100 < u64::from(percent)
}

// Rule — Cooldown applies only while its observed remaining time is strictly positive.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures fleet_in_cooldown_rule(remaining_ns, hold)))]
pub fn fleet_in_cooldown(remaining_ns: Option<u128>) -> bool {
    matches!(remaining_ns, Some(remaining) if remaining > 0)
}

// Rule — A new Agent at cache capacity evicts one entry. Replacing any existing Agent keeps the other entries.
#[cfg_attr(verus_keep_ghost, verus_spec(evict => ensures fleet_insertion_evicts_rule(already_present, count, limit, evict)))]
pub fn fleet_insertion_evicts(already_present: bool, count: usize, limit: usize) -> bool {
    !already_present && count >= limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetPrepared {
    Reused,
    Audited,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetPreparation {
    Success(FleetPrepared),
    Failed,
}

// Rule — Preserve the original successful preparation kind. Both timeout and Store refusal report failure.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures fleet_preparation_rule(&observed, outcome)))]
pub fn fleet_preparation<Error, Timeout>(
    observed: Result<Result<FleetPrepared, Error>, Timeout>,
) -> FleetPreparation {
    match observed {
        Ok(Ok(prepared)) => FleetPreparation::Success(prepared),
        Ok(Err(_)) | Err(_) => FleetPreparation::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FleetSnapshot {
    Missing,
    Deleted,
    Trusted,
    NeedsPreparation,
}

// Rule — Only a present, untrusted Agent whose recorded status is not Deleted needs preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures fleet_snapshot_rule(&observed, &next)))]
pub fn fleet_snapshot(observed: Option<(AgentStatus, bool)>) -> FleetSnapshot {
    match observed {
        None => FleetSnapshot::Missing,
        Some((AgentStatus::Deleted, _)) => FleetSnapshot::Deleted,
        Some((_, true)) => FleetSnapshot::Trusted,
        Some((_, false)) => FleetSnapshot::NeedsPreparation,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FleetPercentage {
    Disabled,
    Enabled,
    Invalid,
}

// Rule — The configured rollout accepts zero through one hundred. Only zero skips cohort selection.
#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures fleet_percentage_rule(percent, stage)))]
pub fn fleet_percentage(percent: u8) -> FleetPercentage {
    if percent == 0 {
        FleetPercentage::Disabled
    } else if percent <= 100 {
        FleetPercentage::Enabled
    } else {
        FleetPercentage::Invalid
    }
}

// Rule — An explicitly enabled Agent keeps bounded logs without consulting its fleet cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(enabled =>
    requires fleet_read_one_selection(explicit, select),
    ensures fleet_log_enabled_rule(explicit, select, enabled)
))]
pub fn fleet_log_enabled(explicit: bool, select: impl FnOnce() -> bool) -> bool {
    explicit || select()
}
