//! Preserve the registration activation gate and bounded capacity counter.

#[cfg(feature = "reporting")]
use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("registration_capacity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationMarker {
    Missing,
    Readable,
    Unreadable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationOpen {
    MissingActivation,
    Open { activated: bool, quarantine: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures registration_open_rule(writes_enabled, marker, open)))]
pub fn registration_open(writes_enabled: bool, marker: RegistrationMarker) -> RegistrationOpen {
    match marker {
        RegistrationMarker::Missing if writes_enabled => RegistrationOpen::MissingActivation,
        RegistrationMarker::Missing => RegistrationOpen::Open { activated: false, quarantine: false },
        RegistrationMarker::Readable => RegistrationOpen::Open { activated: true, quarantine: false },
        RegistrationMarker::Unreadable => RegistrationOpen::Open { activated: true, quarantine: true },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationCountError {
    Activation,
    Count,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationAvailability {
    Refuse,
    CheckObservation { upper: u64 },
    ReadCount { upper: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REGISTRATION_EVIDENCE_COUNT: usize = 14;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationEvidence {
    Known,
    Find { index: usize },
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationBodyFailure<E> {
    Unreadable,
    Driver { error: E, retry: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationBodyDisposition<E> {
    Refuse,
    Retry,
    Driver(E),
}

#[cfg(feature = "reporting")]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RegistrationCommit<E> {
    Return,
    Retry,
    Unknown(E),
    Failed(E),
}

#[cfg(feature = "reporting")]
#[cfg_attr(verus_keep_ghost, verus_spec(disposition => ensures registration_commit_rule(result, disposition)))]
pub fn registration_commit<E>(result: CommitResolution<E>) -> RegistrationCommit<E> {
    match result {
        CommitResolution::Committed => RegistrationCommit::Return,
        CommitResolution::Retry(_) => RegistrationCommit::Retry,
        CommitResolution::Unknown(error) => RegistrationCommit::Unknown(error),
        CommitResolution::Failed(error) => RegistrationCommit::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures registration_evidence_next_rule(found, index, next)))]
pub fn registration_evidence_next(found: bool, index: usize) -> RegistrationEvidence {
    if found {
        RegistrationEvidence::Known
    } else if index < REGISTRATION_EVIDENCE_COUNT {
        RegistrationEvidence::Find { index }
    } else {
        RegistrationEvidence::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registration_retained_count_rule(activation, count, result)))]
pub fn registration_retained_count(
    activation: Option<i64>,
    count: Option<i64>,
) -> Result<u64, RegistrationCountError> {
    if !matches!(activation, Some(value) if value >= 0) {
        return Err(RegistrationCountError::Activation);
    }
    match count {
        Some(value) if value >= 0 => Ok(value as u64),
        _ => Err(RegistrationCountError::Count),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures registration_upper_bound_rule(limit, bound)))]
pub fn registration_upper_bound(limit: Option<u32>) -> i64 {
    match limit {
        Some(limit) => i64::from(limit),
        None => i64::MAX,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures registration_unactivated_rule(limit, required, observed, allowed)))]
pub fn registration_unactivated(limit: Option<u32>, required: bool, observed: bool) -> bool {
    limit.is_none() && !required && !observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures registration_availability_read_rule(limit, required, plan)))]
pub fn registration_availability_read(
    limit: Result<Option<u32>, ()>,
    required: bool,
) -> RegistrationAvailability {
    match limit {
        Err(()) => RegistrationAvailability::Refuse,
        Ok(None) if !required => RegistrationAvailability::CheckObservation { upper: i64::MAX as u64 },
        Ok(limit) => RegistrationAvailability::ReadCount { upper: registration_upper_bound(limit) as u64 },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures registration_available_count_rule(count, upper, allowed)))]
pub fn registration_available_count(count: Result<u64, RegistrationCountError>, upper: u64) -> bool {
    matches!(count, Ok(value) if value < upper)
}

#[cfg_attr(verus_keep_ghost, verus_spec(disposition => ensures registration_body_failure_rule(failure, disposition)))]
pub fn registration_body_failure<E>(failure: RegistrationBodyFailure<E>) -> RegistrationBodyDisposition<E> {
    match failure {
        RegistrationBodyFailure::Unreadable => RegistrationBodyDisposition::Refuse,
        RegistrationBodyFailure::Driver { retry: true, .. } => RegistrationBodyDisposition::Retry,
        RegistrationBodyFailure::Driver { error, retry: false } => RegistrationBodyDisposition::Driver(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures registration_activation_retry_rule(driver, retry)))]
pub fn registration_activation_retry(driver: Option<bool>) -> bool {
    matches!(driver, Some(true))
}
