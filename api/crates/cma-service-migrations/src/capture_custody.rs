//! Exact field observations for the fenced capture release.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_custody_spec.rs");

use super::capture_rules::{fence_field, FenceField};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CaptureScalar<'a> {
    Missing,
    Null,
    Int32(i32),
    Int64(i64),
    Text(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_scalar_equal_rule(left, right, result)))]
pub fn capture_scalar_equal(left: CaptureScalar<'_>, right: CaptureScalar<'_>) -> bool {
    match (left, right) {
        (CaptureScalar::Missing, CaptureScalar::Missing)
        | (CaptureScalar::Null, CaptureScalar::Null) => true,
        (CaptureScalar::Int32(left), CaptureScalar::Int32(right)) => left == right,
        (CaptureScalar::Int64(left), CaptureScalar::Int64(right)) => left == right,
        (CaptureScalar::Text(left), CaptureScalar::Text(right)) => left == right,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_field_presence_rule(cell, result)))]
pub fn capture_field_present(cell: CaptureScalar<'_>) -> usize {
    if matches!(cell, CaptureScalar::Missing) {
        0
    } else {
        1
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureRuntime<'a> {
    pub total_fields: usize,
    pub id: CaptureScalar<'a>,
    pub version: CaptureScalar<'a>,
    pub bound_at: CaptureScalar<'a>,
    pub generation: CaptureScalar<'a>,
    pub boot: CaptureScalar<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_runtime_inventory_rule(runtime, result)))]
pub fn capture_runtime_inventory(runtime: &CaptureRuntime<'_>) -> bool {
    let known = capture_field_present(runtime.id)
        + capture_field_present(runtime.version)
        + capture_field_present(runtime.bound_at)
        + capture_field_present(runtime.generation)
        + capture_field_present(runtime.boot);
    known == runtime.total_fields
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_runtime_matches_rule(recorded, &held, result)))]
pub fn capture_runtime_matches(
    recorded: Option<&CaptureRuntime<'_>>,
    held: CaptureRuntime<'_>,
) -> bool {
    let Some(recorded) = recorded else {
        return false;
    };
    capture_runtime_inventory(recorded)
        && capture_runtime_inventory(&held)
        && capture_scalar_equal(recorded.id, held.id)
        && capture_scalar_equal(recorded.version, held.version)
        && capture_scalar_equal(recorded.bound_at, held.bound_at)
        && capture_scalar_equal(recorded.generation, held.generation)
        && capture_scalar_equal(recorded.boot, held.boot)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureIntField {
    Missing,
    Value(i64),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_optional_int_rule(observed, result)))]
pub fn capture_optional_int(observed: CaptureScalar<'_>) -> CaptureIntField {
    match observed {
        CaptureScalar::Missing | CaptureScalar::Null => CaptureIntField::Missing,
        CaptureScalar::Int32(value) => CaptureIntField::Value(value as i64),
        CaptureScalar::Int64(value) => CaptureIntField::Value(value),
        _ => CaptureIntField::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_counter_default_rule(observed, result)))]
pub fn capture_counter_default(observed: CaptureScalar<'_>) -> Option<i64> {
    match observed {
        CaptureScalar::Missing => Some(0),
        CaptureScalar::Int32(value) => Some(value as i64),
        CaptureScalar::Int64(value) => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_operation_identity_rule(recorded, expected, result)))]
pub fn capture_operation_identity(recorded: &str, expected: &str) -> bool {
    super::capture_rules::expected_release_token(recorded, expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureFenceFields<T> {
    pub revision: Option<T>,
    pub record_revision: Option<T>,
    pub operation_fence: Option<T>,
    pub operation_lease: Option<T>,
    pub next_work_fence: Option<T>,
    pub work_lease: Option<T>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_fence_fields_rule(&fields, result@)))]
pub fn capture_fence_fields<T>(fields: CaptureFenceFields<T>) -> [FenceField<'static, T>; 6] {
    [
        fence_field("$revision", fields.revision),
        fence_field("$record.revision", fields.record_revision),
        fence_field("$op_fence", fields.operation_fence),
        fence_field("$op_lease", fields.operation_lease),
        fence_field(
            "$record.lifecycle.checkpoint_capture.work.next_fence",
            fields.next_work_fence,
        ),
        fence_field(
            "$record.lifecycle.checkpoint_capture.work.lease",
            fields.work_lease,
        ),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_operation_lease_rules(&observed, &result)))]
pub fn capture_operation_lease_fields<T>(
    observed: Option<(Option<T>, Option<T>)>,
) -> Option<[FenceField<'static, T>; 2]> {
    match observed {
        Some((operation, admitted)) => Some([
            fence_field("$op_lease.op_fence", operation),
            fence_field("$op_lease.admitted_fence", admitted),
        ]),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_work_lease_fields_rule(&observed, &result)))]
pub fn capture_work_lease_field<T>(observed: Option<Option<T>>) -> Option<FenceField<'static, T>> {
    match observed {
        Some(value) => Some(fence_field(
            "$record.lifecycle.checkpoint_capture.work.lease.fence",
            value,
        )),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureParentFields<T> {
    pub identity: Option<T>,
    pub status: Option<T>,
    pub embedded_status: Option<T>,
    pub runtime: Option<T>,
    pub lifecycle_operation: Option<T>,
    pub next_authority: Option<T>,
    pub epoch_high_water: Option<T>,
    pub hold: Option<T>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_parent_fields_rule(&fields, result@)))]
pub fn capture_parent_fields<T>(fields: CaptureParentFields<T>) -> [FenceField<'static, T>; 8] {
    [
        fence_field("$record.id", fields.identity),
        fence_field("$status", fields.status),
        fence_field("$record.status", fields.embedded_status),
        fence_field("$record.runtime", fields.runtime),
        fence_field("$record.lifecycle.operation", fields.lifecycle_operation),
        fence_field("$record.lifecycle.next_authority", fields.next_authority),
        fence_field(
            "$record.lifecycle.checkpoint_epoch_high_water",
            fields.epoch_high_water,
        ),
        fence_field("$record.lifecycle.checkpoint_capture", fields.hold),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureOutcome<'a, Clock, Row> {
    pub category: &'a str,
    pub capture_id: &'a str,
    pub revision: i64,
    pub epoch: i64,
    pub abandoned_at: Clock,
    pub predecessor: Row,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_outcome_rule(&write, capture_id, clock, predecessor, &result)))]
pub fn capture_outcome<'a, Clock, Row>(
    write: super::capture_rules::CaptureWrite,
    capture_id: &'a str,
    clock: Clock,
    predecessor: Row,
) -> CaptureOutcome<'a, Clock, Row> {
    CaptureOutcome {
        category: "abandoned",
        capture_id,
        revision: write.revision,
        epoch: write.epoch,
        abandoned_at: clock,
        predecessor,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureReleaseCandidate<T> {
    StillHeld(T),
    AlreadyAbsent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_release_candidate_rule(&observed, &result)))]
pub fn capture_release_candidate<T>(observed: Option<T>) -> CaptureReleaseCandidate<T> {
    match observed {
        Some(row) => CaptureReleaseCandidate::StillHeld(row),
        None => CaptureReleaseCandidate::AlreadyAbsent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureTokenSeed<'a> {
    Raw(&'a str),
    Continuation {
        operation: &'a str,
        qualifier: &'static str,
        generation: i64,
    },
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_token_seed_rule(operation, generation, result)))]
pub fn capture_token_seed(operation: &str, generation: i64) -> CaptureTokenSeed<'_> {
    use super::capture_rules::{resume_generation_plan, ResumeGeneration};
    match resume_generation_plan(generation) {
        ResumeGeneration::Initial => CaptureTokenSeed::Raw(operation),
        ResumeGeneration::Continuation(generation) => CaptureTokenSeed::Continuation {
            operation,
            qualifier: "writer-hold",
            generation,
        },
        ResumeGeneration::Invalid => CaptureTokenSeed::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_operation_present_rule(observed, result)))]
pub fn capture_operation_present(observed: CaptureScalar<'_>) -> bool {
    !matches!(observed, CaptureScalar::Missing | CaptureScalar::Null)
}
