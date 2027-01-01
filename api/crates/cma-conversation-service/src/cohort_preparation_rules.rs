//! Startup cohort admission and exact preparation outcomes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cohort_preparation_rules_spec.rs");

// Rule — A cohort of at most sixteen Agents may reach the preparation clock and Store.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures cohort_within_limit_rule(count, allowed)))]
pub fn cohort_within_limit(count: usize) -> bool {
    count <= 16
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparationError {
    AgentMissing,
    Failed(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CohortMemberAction {
    Insert,
    RemoveMissing,
    Refuse(&'static str),
}

// Rule — Admit only a confirmed preparation. A missing Agent removes only itself, and any other failure ends the cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures cohort_member_action_rule(&result, &action)))]
pub fn cohort_member_action(result: Result<(), PreparationError>) -> CohortMemberAction {
    match result {
        Ok(()) => CohortMemberAction::Insert,
        Err(PreparationError::AgentMissing) => CohortMemberAction::RemoveMissing,
        Err(PreparationError::Failed(message)) => CohortMemberAction::Refuse(message),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparationTimer {
    Agent,
    Cohort,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparationExit<Value, Failure> {
    Confirmed(Value),
    Refused(Failure),
    TimedOut(PreparationTimer),
}

// Rule — Forward the exact completed result and identify the timer that actually expired.
#[cfg_attr(verus_keep_ghost, verus_spec(exit => ensures cohort_preparation_exit_rule(timer, &observed, &exit)))]
pub fn cohort_preparation_exit<Value, Failure, Elapsed>(
    timer: PreparationTimer,
    observed: Result<Result<Value, Failure>, Elapsed>,
) -> PreparationExit<Value, Failure> {
    match observed {
        Ok(Ok(value)) => PreparationExit::Confirmed(value),
        Ok(Err(failure)) => PreparationExit::Refused(failure),
        Err(_) => PreparationExit::TimedOut(timer),
    }
}

// Rule — Each timer keeps its original seconds and identifies its own expiration.
#[cfg_attr(verus_keep_ghost, verus_spec(policy => ensures cohort_timer_policy_rule(timer, policy)))]
pub fn cohort_timer_policy(timer: PreparationTimer) -> (u64, &'static str) {
    match timer {
        PreparationTimer::Agent => (10, "Agent log preparation timed out"),
        PreparationTimer::Cohort => (60, "Agent log cohort preparation exceeded 60 seconds"),
    }
}

impl From<&'static str> for PreparationError {
    // formal: no decision — Preserve the supplied diagnostic in the failure variant.
    fn from(message: &'static str) -> Self {
        Self::Failed(message)
    }
}

// Rule — Only an update matching exactly one Agent can reach commit.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures cohort_cas_result_rule(matched_count, &outcome)))]
pub fn cohort_cas_result(matched_count: u64) -> Result<(), PreparationError> {
    if matched_count == 1 {
        Ok(())
    } else {
        Err(PreparationError::Failed(
            "preparation conflicted with an Agent writer",
        ))
    }
}

// Rule — Admit only after a positive commit confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures cohort_commit_result_rule(confirmed, &outcome)))]
pub fn cohort_commit_result(confirmed: bool) -> Result<(), PreparationError> {
    if confirmed {
        Ok(())
    } else {
        Err(PreparationError::Failed(
            "preparation commit unconfirmed; cohort remains disabled",
        ))
    }
}

// Rule — Only a valid audited checkpoint can become preparation metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures cohort_checkpoint_result_rule(&observed, &outcome)))]
pub fn cohort_checkpoint_result<Checkpoint, Error>(
    observed: Result<(Checkpoint, bool), Error>,
) -> Result<Checkpoint, PreparationError> {
    match observed {
        Ok((checkpoint, true)) => Ok(checkpoint),
        _ => Err(PreparationError::Failed(
            "preparation semantic checkpoint unavailable",
        )),
    }
}
