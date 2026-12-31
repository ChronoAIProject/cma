#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::manifest_checksum_rule(registered, supplied, result)))]
pub fn validate_manifest_checksum(registered: &str, supplied: &str) -> crate::Result<()> {
    if registered == supplied {
        Ok(())
    } else {
        Err("manifest definition drift")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimStep {
    CheckHistory,
    CheckCompletion(bool),
    AcquireLease(bool),
    InterruptOlderAttempts,
    InsertAttempt { legacy: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimPlan<'a> {
    pub prerequisites: &'a [&'a str],
    pub steps: Vec<ClaimStep>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::claim_plan_rule(prerequisites, legacy, followup, &result)))]
pub fn plan_claim<'a>(prerequisites: &'a [&'a str], legacy: bool, followup: bool) -> ClaimPlan<'a> {
    let mut steps = Vec::new();
    steps.push(ClaimStep::CheckHistory);
    if !legacy {
        steps.push(ClaimStep::CheckCompletion(followup));
    }
    steps.push(ClaimStep::AcquireLease(!legacy));
    steps.push(ClaimStep::InterruptOlderAttempts);
    steps.push(ClaimStep::InsertAttempt { legacy });
    ClaimPlan {
        prerequisites: if legacy { &[] } else { prerequisites },
        steps,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::claim_order_rule(completed, followup, result)))]
pub fn check_completion_for_claim(completed: bool, followup: bool) -> crate::Result<()> {
    match (completed, followup) {
        (true, false) => Err("migration already completed; rerun status"),
        (false, true) => Err("migration completion is required before follow-up preparation"),
        _ => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionLock {
    Idle {
        holder_empty: bool,
        no_pending_effect: bool,
    },
    Active {
        different_manifest: bool,
        checksum_matches: bool,
        has_holder: bool,
    },
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::completion_observer_rule(current, completed, &lock, result)))]
pub fn observes_completed_lease(
    current: Option<i64>,
    completed: i64,
    lock: CompletionLock,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    if current < completed {
        return false;
    }
    match lock {
        CompletionLock::Idle {
            holder_empty,
            no_pending_effect,
        } => idle_observation(holder_empty, Some(!no_pending_effect)),
        CompletionLock::Active {
            different_manifest,
            checksum_matches,
            has_holder,
        } => current > completed && different_manifest && checksum_matches && has_holder,
        CompletionLock::Invalid => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimObservation {
    PrerequisiteCompleted(bool),
    UnknownHistoryPresent(bool),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures super::claim_observation_rule(observation, result),
))]
pub fn check_claim_observation(observation: ClaimObservation) -> crate::Result<()> {
    match observation {
        ClaimObservation::PrerequisiteCompleted(false) => {
            Err("migration prerequisite is incomplete")
        }
        ClaimObservation::UnknownHistoryPresent(true) => {
            Err("unknown migration history or checksum; older migrator refused")
        }
        ClaimObservation::PrerequisiteCompleted(true)
        | ClaimObservation::UnknownHistoryPresent(false) => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures super::claim_readback_rule(fence, started, result),
))]
pub fn claim_readback<T>(fence: Option<i64>, started: Option<T>) -> crate::Result<(i64, T)> {
    let fence = fence.ok_or("invalid migration fence")?;
    let started = started.ok_or("invalid migration clock")?;
    Ok((fence, started))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures super::prepared_followup_rule(ready, active_is_null, pending, result),
))]
pub fn observes_prepared_followup(
    ready: bool,
    active_is_null: bool,
    pending: Option<bool>,
) -> bool {
    match pending {
        Some(pending) => active_is_null && idle_observation(ready, Some(pending)),
        None => false,
    }
}

// Shared idle check. The completed-attempt observer supplies holder absence;
// the follow-up supplies completed schema inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures super::idle_observation_rule(qualified, pending, result),
))]
pub fn idle_observation(qualified: bool, pending: Option<bool>) -> bool {
    qualified && matches!(pending, Some(false))
}
