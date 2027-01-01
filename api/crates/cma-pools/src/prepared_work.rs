//! Receipt and timestamp rules shared by prepared work writes.

use crate::prepared_state::{can_finish_prepared_work, WarmSandboxState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("prepared_work_spec.rs");

/// Exactly one matched reservation confirms the guarded write.
// Rule — Accept exactly one matching guarded reservation write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_write_matched_rule(count, result)))]
pub fn prepared_write_matched(count: u64) -> bool {
    count == 1
}

/// Widen parsed UTC seconds to BSON milliseconds when the value fits.
// Rule — Convert parsed UTC seconds to signed BSON milliseconds without overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_timestamp_millis_rule(seconds, result)))]
pub fn prepared_timestamp_millis(seconds: Option<u64>) -> Option<i64> {
    let seconds = seconds?;
    if seconds <= i64::MAX as u64 / 1000 {
        Some((seconds * 1000) as i64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedCompletionEvidence {
    pub same_id: bool,
    pub same_plan: bool,
    pub same_creation_time: bool,
    pub observation_in_order: bool,
    pub check_in_order: bool,
    pub valid_observation: bool,
    pub valid_check_time: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparedHomeEffect {
    Upsert,
    Settle,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedWorkCompletion {
    pub revision: u64,
    pub home: Option<PreparedHomeEffect>,
}

// Rule — Require exact reservation custody and choose the Home debt effect for the state transition.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures prepared_completion_plan_rule(current, next, held_revision, next_revision, evidence, plan)))]
pub fn plan_prepared_completion(
    current: WarmSandboxState,
    next: WarmSandboxState,
    held_revision: u64,
    next_revision: u64,
    evidence: PreparedCompletionEvidence,
) -> Option<PreparedWorkCompletion> {
    if !evidence.same_id
        || !evidence.same_plan
        || !evidence.same_creation_time
        || next_revision != held_revision
        || !can_finish_prepared_work(current, next)
        || !evidence.observation_in_order
        || !evidence.check_in_order
        || !evidence.valid_observation
        || !evidence.valid_check_time
    {
        return None;
    }

    let revision = next_revision.checked_add(1)?;
    let home = match (current, next) {
        (_, WarmSandboxState::Retired) => Some(PreparedHomeEffect::Settle),
        (WarmSandboxState::Retiring, _) => None,
        (_, WarmSandboxState::Retiring) => Some(PreparedHomeEffect::Upsert),
        _ => None,
    };
    Some(PreparedWorkCompletion { revision, home })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparedRetryObservation {
    CommitRetry,
    CommitUnknown,
    CommitFailed,
    BodyError { transient: bool },
}

// Rule — Allow repeating only a confirmed transient result below the attempt limit.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures prepared_retry_rule(observation, attempt, limit, retry)))]
pub fn prepared_completion_retries(
    observation: PreparedRetryObservation,
    attempt: usize,
    limit: usize,
) -> bool {
    attempt < limit
        && match observation {
            PreparedRetryObservation::CommitRetry => true,
            PreparedRetryObservation::CommitUnknown => false,
            PreparedRetryObservation::CommitFailed => false,
            PreparedRetryObservation::BodyError { transient } => transient,
        }
}
