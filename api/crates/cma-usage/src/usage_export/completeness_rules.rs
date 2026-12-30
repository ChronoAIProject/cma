use super::EvidenceError;
use crate::completeness_contract::{compare_utf8, Basis, Coverage, Dimension};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedRevision {
    Unchanged,
    Changed(Option<i64>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures semantic_exclusions_rule(result)))]
pub fn semantic_exclusions() -> [&'static str; 4] {
    [
        "statement_id",
        "revision",
        "previous_statement_digest",
        "positions",
    ]
}

/// An unchanged semantic digest requires no publication or predecessor validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    completeness_revision_rule(previous, result)
))]
pub fn completeness_revision(
    previous: Option<RetainedRevision>,
) -> Result<Option<u64>, EvidenceError> {
    match previous {
        None => Ok(Some(1)),
        Some(RetainedRevision::Unchanged) => Ok(None),
        // Statement validation handles revision zero after reading the predecessor digest.
        Some(RetainedRevision::Changed(Some(revision))) if (-1..i64::MAX).contains(&revision) => {
            Ok(Some((revision + 1) as u64))
        }
        Some(RetainedRevision::Changed(_)) => Err(EvidenceError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    predecessor_digest_rule(previous, result)
))]
pub fn predecessor_digest(previous: Option<Option<&str>>) -> Result<Option<&str>, EvidenceError> {
    match previous {
        None => Ok(None),
        Some(Some(digest)) => Ok(Some(digest)),
        Some(None) => Err(EvidenceError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    completeness_size_rule(bytes, result)
))]
pub fn completeness_size_allowed(bytes: usize) -> bool {
    bytes <= 512 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_text_matches_rule(stored, expected, result)
))]
pub fn retained_text_matches(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(text) => matches!(compare_utf8(text, expected), std::cmp::Ordering::Equal),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocatedResource {
    Runtime,
    Home,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_resource_rule(dimension, running, disk_gib, result)
))]
pub fn allocated_resource(
    dimension: Dimension,
    running: bool,
    disk_gib: u32,
) -> Option<AllocatedResource> {
    if running && matches!(dimension, Dimension::Cpu | Dimension::Memory) {
        Some(AllocatedResource::Runtime)
    } else if disk_gib > 0 && matches!(dimension, Dimension::Disk) {
        Some(AllocatedResource::Home)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    coverage_fields_rule(dimension, basis, result)
))]
pub fn coverage_fields(dimension: Dimension, basis: Basis) -> (&'static str, &'static str) {
    let (name, allocated, measured) = match dimension {
        Dimension::Cpu => (
            "cpu",
            "sandbox_cpu_millis_seconds",
            "sandbox_cpu_core_nanoseconds_v1",
        ),
        Dimension::Memory => (
            "memory",
            "sandbox_memory_mib_seconds",
            "sandbox_memory_working_set_byte_milliseconds_v1",
        ),
        Dimension::Disk => (
            "disk",
            "sandbox_disk_gib_seconds",
            "sandbox_disk_used_byte_milliseconds_v1",
        ),
    };
    let quantity = match basis {
        Basis::Allocated => allocated,
        Basis::Measured => measured,
    };
    (name, quantity)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_fact_coverage_rule(quality, quantity, result)
))]
pub fn allocated_fact_coverage(
    quality: &str,
    quantity: Option<&str>,
) -> Result<Coverage, EvidenceError> {
    use std::cmp::Ordering::Equal;

    if matches!(compare_utf8(quality, "observed"), Equal) {
        if matches!(quantity, Some(value) if matches!(compare_utf8(value, "0"), Equal)) {
            Ok(Coverage::ObservedZero)
        } else if quantity.is_some() {
            Ok(Coverage::Observed)
        } else {
            Err(EvidenceError::Corrupt)
        }
    } else if matches!(compare_utf8(quality, "partial"), Equal) {
        Ok(Coverage::Partial)
    } else if matches!(compare_utf8(quality, "missing"), Equal) {
        Ok(Coverage::Missing)
    } else if matches!(compare_utf8(quality, "estimated"), Equal) {
        Ok(Coverage::Estimated)
    } else {
        Err(EvidenceError::Corrupt)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinuteOutcome {
    Staged,
    Retry(&'static str),
    Held(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outcome_fields_rule(outcome, result)
))]
pub fn outcome_fields(outcome: MinuteOutcome) -> (&'static str, Option<&'static str>) {
    match outcome {
        MinuteOutcome::Staged => ("staged", None),
        MinuteOutcome::Retry(reason) => ("pending", Some(reason)),
        MinuteOutcome::Held(reason) => ("held", Some(reason)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outcome_attempts_rule(previous, result)
))]
pub fn outcome_attempts(previous: Option<i64>) -> Result<i64, EvidenceError> {
    previous
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(EvidenceError::Corrupt)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_retry_delay_rule(attempts, result)
))]
pub fn allocated_retry_delay(attempts: i64) -> i64 {
    match attempts {
        ..=0 => 60,
        1 => 120,
        2 => 240,
        3 => 480,
        4 => 960,
        5 => 1920,
        _ => 3600,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetryUpdate {
    Leave,
    Clear,
    Schedule(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    allocated_retry_update_rule(basis, outcome, attempts, result)
))]
pub fn allocated_retry_update(basis: Basis, outcome: MinuteOutcome, attempts: i64) -> RetryUpdate {
    match (basis, outcome) {
        (Basis::Measured, _) => RetryUpdate::Leave,
        (Basis::Allocated, MinuteOutcome::Retry(_)) => {
            RetryUpdate::Schedule(allocated_retry_delay(attempts))
        }
        (Basis::Allocated, _) => RetryUpdate::Clear,
    }
}
