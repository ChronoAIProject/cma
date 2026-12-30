//! Discovery, admission limits and outcome accounting for accepted capacity recovery.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_scheduler_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryLane {
    Admitted,
    ExpiredLease,
}

// Rule — Alternate between admitted work and expired leases, preserving a separate cursor for each lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_recovery_lane_rule(expired_next, result)))]
pub fn capacity_recovery_lane(expired_next: bool) -> (RecoveryLane, usize, bool) {
    if expired_next {
        (RecoveryLane::ExpiredLease, 1, false)
    } else {
        (RecoveryLane::Admitted, 0, true)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacitySweepAction {
    WaitForSchema,
    Discover,
    Drain,
}

// Rule — A missing schema prevents all work. Otherwise retain a nonempty queue before discovering another page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_sweep_action_rule(installed, queued, result)))]
pub fn capacity_sweep_action(installed: bool, queued: usize) -> CapacitySweepAction {
    if !installed {
        CapacitySweepAction::WaitForSchema
    } else if queued == 0 {
        CapacitySweepAction::Discover
    } else {
        CapacitySweepAction::Drain
    }
}

// Rule — A discovery page may contain at most thirty-two accepted requests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_recovery_page_rule(count, result)))]
pub fn capacity_recovery_page(count: usize) -> bool {
    count <= 32
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const CAPACITY_CLAIMS_PER_SWEEP: usize = 2;

// Rule — Take the queued prefix up to the two-claim limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_recovery_claims_rule(queued, result)))]
pub fn capacity_recovery_claims(queued: usize) -> usize {
    queued.min(CAPACITY_CLAIMS_PER_SWEEP)
}

// Rule — Count completed work only when its recorded commit reports Completed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_capacity_completion_rule(recorded, result)))]
pub fn recorded_capacity_completion(recorded: Option<bool>) -> bool {
    matches!(recorded, Some(true))
}

// Rule — Successful completed work adds one completion. A refusal adds one refusal. An incomplete success adds neither.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_recovery_counts_rule(outcome, result)))]
pub fn capacity_recovery_counts(outcome: Result<bool, ()>) -> (usize, usize) {
    match outcome {
        Ok(true) => (1, 0),
        Ok(false) => (0, 0),
        Err(()) => (0, 1),
    }
}
