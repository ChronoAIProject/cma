//! Decisions for a fenced predecessor checkpoint capture release.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FenceField<'a, T> {
    Missing { path: &'a str },
    Equal { path: &'a str, value: T },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_field_rule(path, &value, &result)))]
pub fn fence_field<T>(path: &str, value: Option<T>) -> FenceField<'_, T> {
    match value {
        None => FenceField::Missing { path },
        Some(value) => FenceField::Equal { path, value },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_revision_rule(outer, inner, result)))]
pub fn valid_release_revision(outer: i64, inner: Option<i64>) -> bool {
    outer > 0 && matches!(inner, Some(value) if value == outer)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_fence_rule(fence, admitted, result)))]
pub fn valid_admitted_fence(fence: i64, admitted: Option<i64>) -> bool {
    fence > 0 && !matches!(admitted, Some(value) if value <= 0 || value > fence)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReleaseObservations<'a> {
    pub row_id: &'a str,
    pub record_id: Option<&'a str>,
    pub row_status: &'a str,
    pub record_status: Option<&'a str>,
    pub lifecycle_operation_present: bool,
    pub capture_phase: Option<&'a str>,
    pub epoch: i64,
    pub high_water: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_observation_rule(&observed, result)))]
pub fn may_abandon_capture(observed: ReleaseObservations<'_>) -> bool {
    matches!(observed.record_id, Some(id) if id == observed.row_id)
        && (observed.row_status == "active"
            || observed.row_status == "retiring"
            || observed.row_status == "failed")
        && matches!(observed.record_status, Some(status) if status == observed.row_status)
        && !observed.lifecycle_operation_present
        && matches!(observed.capture_phase, Some(phase) if phase == "capture" || phase == "resume_writers")
        && observed.epoch > 0
        && observed.high_water >= 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CaptureWrite {
    pub revision: i64,
    pub epoch: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_write_rule(revision, epoch, high_water, &result)))]
pub fn capture_write(revision: i64, epoch: i64, high_water: i64) -> Option<CaptureWrite> {
    if revision == i64::MAX {
        return None;
    }
    Some(CaptureWrite {
        revision: revision + 1,
        epoch: if epoch > high_water {
            epoch
        } else {
            high_water
        },
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_acknowledged_rule(modified, result)))]
pub fn capture_release_acknowledged(modified: u64) -> bool {
    modified == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_authority_generation_rule(generation, next, result)))]
pub fn valid_release_authority_generation(generation: i64, next: Option<i64>) -> bool {
    generation > 0 && matches!(next, Some(next) if generation < next)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_token_readback_rule(actual, expected, result)))]
pub fn expected_release_token(actual: &str, expected: &str) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_byte_rule(value, result)))]
pub fn capture_byte(value: Option<i64>) -> bool {
    matches!(value, Some(value) if 0 <= value && value <= u8::MAX as i64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures positive_timestamp_rule(millis, result)))]
pub fn nonnegative_timestamp(millis: Option<i64>) -> bool {
    matches!(millis, Some(value) if value >= 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_work_step_rule(field_count, kind, next_fence, result)))]
pub fn valid_capture_work_step(field_count: usize, kind: Option<&str>, next_fence: i64) -> bool {
    field_count == 1
        && matches!(kind, Some(kind) if kind == "run_lifecycle_operation")
        && next_fence > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_work_lease_rule(field_count, fence, next_fence, result)))]
pub fn release_work_lease_valid(field_count: usize, fence: i64, next_fence: i64) -> bool {
    field_count == 3 && fence > 0 && fence < next_fence
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempts_fit_rule(attempts, result)))]
pub fn attempts_fit(attempts: i64) -> bool {
    0 <= attempts && attempts <= u32::MAX as i64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumeGeneration {
    Initial,
    Continuation(i64),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_generation_rule(generation, result)))]
pub fn resume_generation_plan(generation: i64) -> ResumeGeneration {
    if generation == 0 {
        ResumeGeneration::Initial
    } else if generation > 0 {
        ResumeGeneration::Continuation(generation)
    } else {
        ResumeGeneration::Invalid
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const CAPTURE_FENCE_CHANGED: &str =
    "predecessor checkpoint capture fence changed during convergence";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_fence_presence_rule(observation, result)))]
pub fn capture_fence_present<T>(observation: Option<&T>) -> Result<(), &'static str> {
    if observation.is_some() {
        Ok(())
    } else {
        Err(CAPTURE_FENCE_CHANGED)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_operation_fence_rule(fence, result)))]
pub fn valid_capture_operation_fence(fence: i64) -> bool {
    fence >= 0
}

#[cfg(test)]
#[path = "capture_rules_tests.rs"]
mod tests;
