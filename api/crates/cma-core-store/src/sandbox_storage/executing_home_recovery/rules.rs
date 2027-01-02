//! Match the persisted pool claim guard to its original Create operation.

use crate::stored_value::rules::StoredValue;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimGuardIdentity<'a> {
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub runtime_generation: u64,
    pub claim_key: &'a str,
}

/// Rule — Bind the claim key and runtime generation to the exact original operation and originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures claim_guard_identity_rule(guard, operation, accepted)))]
pub fn claim_guard_matches(
    guard: ClaimGuardIdentity<'_>,
    operation: ClaimGuardIdentity<'_>,
) -> bool {
    guard.operation_id == operation.operation_id
        && guard.origin_fence == operation.origin_fence
        && guard.runtime_generation == operation.runtime_generation
        && guard.claim_key == operation.claim_key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryOperation {
    Provision,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryPhase {
    Executing,
    Other,
}

/// Only an executing Provision operation can recover its initial Home.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures initial_home_read_rule(operation, phase, read)))]
pub fn initial_home_read(operation: RecoveryOperation, phase: RecoveryPhase) -> bool {
    matches!(operation, RecoveryOperation::Provision) && matches!(phase, RecoveryPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeRecord<'a, T> {
    Detached(&'a T),
    Guard(&'a T),
    Missing,
}

/// The retained detached document has priority over a pool guard.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures home_record_rule(detached, guard, record)))]
pub fn select_home_record<'a, T>(
    detached: Option<&'a T>,
    guard: Option<&'a T>,
) -> HomeRecord<'a, T> {
    match (detached, guard) {
        (Some(row), _) => HomeRecord::Detached(row),
        (None, Some(row)) => HomeRecord::Guard(row),
        (None, None) => HomeRecord::Missing,
    }
}

/// Rule — A record that decides and cannot be read is no missing Home. Beside a Detached authority the guard decides nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures readable_home_record_rule(detached, guard, record)))]
pub fn readable_home_record<'a, T>(
    detached: StoredValue<&'a T>,
    guard: StoredValue<&'a T>,
) -> Result<HomeRecord<'a, T>, ()> {
    match (detached, guard) {
        (StoredValue::Present(row), _) => Ok(select_home_record(Some(row), None)),
        (StoredValue::Absent, StoredValue::Present(row)) => Ok(select_home_record(None, Some(row))),
        (StoredValue::Absent, StoredValue::Absent) => Ok(select_home_record(None, None)),
        _ => Err(()),
    }
}

/// Retain the original pool exactly when the checked guard permits recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_pool_rule(qualified, pool, result)))]
pub fn recover_guarded_pool<T>(qualified: bool, pool: T) -> Option<T> {
    if qualified {
        Some(pool)
    } else {
        None
    }
}

/// Advance from the retained runtime generation without wrapping.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures recovery_admission_generation_rule(high_water, next)))]
pub fn next_recovery_admission_generation(high_water: u64) -> Option<u64> {
    high_water.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RecoveryAgentConflict;

/// Confirm that the two stored generation observations belong to the current Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires captured_agent_answers(source, agent, same_agent),
    ensures recovery_agent_generations_rule(source, agent, same_agent, result)
))]
pub fn recovery_agent_generations<T, SameAgent>(
    source: Option<(&T, u64, u64)>,
    agent: &T,
    same_agent: SameAgent,
) -> Result<Option<(u64, u64)>, RecoveryAgentConflict>
where
    SameAgent: FnOnce(&T, &T) -> bool,
{
    match source {
        Some((captured, opened, retired)) if same_agent(captured, agent) => {
            Ok(Some((opened, retired)))
        }
        Some(_) => Err(RecoveryAgentConflict),
        None => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MissingRecoveryGeneration;

/// Unpublished recovery needs an original generation to check against publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_required_generation_rule(required, generation, result)))]
pub fn recovery_required_generation(
    required: bool,
    generation: Option<u64>,
) -> Result<Option<u64>, MissingRecoveryGeneration> {
    if required && generation.is_none() {
        Err(MissingRecoveryGeneration)
    } else {
        Ok(generation)
    }
}

/// An opened or retired generation at or beyond the target proves publication.
#[cfg_attr(verus_keep_ghost, verus_spec(published => ensures recovery_generation_publication_rule(required, generation, opened, retired, published)))]
pub fn recovery_generation_published(
    required: bool,
    generation: Option<u64>,
    opened: u64,
    retired: u64,
) -> bool {
    match generation {
        Some(target) => required && (opened >= target || retired >= target),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LegacyPublication {
    Opened(u64),
    Retired(u64),
    Other,
}

/// Only an opened or retired generation can confirm publication in a legacy log.
#[cfg_attr(verus_keep_ghost, verus_spec(published => ensures recovery_legacy_publication_rule(target, event, published)))]
pub fn recovery_legacy_event_published(target: Option<u64>, event: LegacyPublication) -> bool {
    match (target, event) {
        (Some(target), LegacyPublication::Opened(observed) | LegacyPublication::Retired(observed)) => {
            observed >= target
        }
        _ => false,
    }
}
