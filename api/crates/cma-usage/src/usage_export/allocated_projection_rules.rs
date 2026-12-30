use super::{
    completeness_rules::{completeness_size_allowed, retained_text_matches},
    contract::{allocated_binding, allocated_sequence, signed_storage},
    EvidenceError,
};
use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_projection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CaptureIndex<'a> {
    pub id: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub stream: Option<&'a str>,
    pub revision: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CaptureIdentity<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub stream: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    capture_index_rule(index, capture, result)
))]
pub fn capture_index_matches(index: CaptureIndex<'_>, capture: CaptureIdentity<'_>) -> bool {
    retained_text_matches(index.id, capture.id)
        && retained_text_matches(index.sandbox, capture.sandbox)
        && retained_text_matches(index.owner, capture.owner)
        && retained_text_matches(index.stream, capture.stream)
        && matches!(
            (signed_storage(capture.revision), index.revision),
            (Ok(expected), Some(stored)) if stored == expected
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StreamScope<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub first_revision: u64,
    pub last_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_scope_rule(stream, capture_owner, capture_sandbox, revision, result)
))]
pub fn stream_contains_capture(
    stream: StreamScope<'_>,
    capture_owner: &str,
    capture_sandbox: &str,
    revision: u64,
) -> bool {
    matches!(compare_utf8(stream.owner, capture_owner), Equal)
        && matches!(compare_utf8(stream.sandbox, capture_sandbox), Equal)
        && stream.first_revision <= revision
        && revision <= stream.last_revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProjectionStep {
    Hold(&'static str),
    Wait,
    Project,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProjectionSource {
    pub gap: bool,
    pub started_at: u64,
    pub ended_at: u64,
    pub running: bool,
    pub disk_gib: u32,
    pub runtime_id: bool,
    pub runtime_generation: bool,
    pub home_id: bool,
    pub home_generation: bool,
    pub previous_revision: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_step_rule(source, projected_revision, result)
))]
pub fn projection_step(
    source: ProjectionSource,
    projected_revision: Option<u64>,
) -> ProjectionStep {
    if source.gap {
        return ProjectionStep::Hold("source_gap");
    }
    if source.ended_at > source.started_at
        && !allocated_binding(
            source.running,
            source.disk_gib > 0,
            source.runtime_id && source.runtime_generation,
            source.home_id && source.home_generation,
        )
    {
        return ProjectionStep::Hold("binding_missing");
    }
    let predecessor_matches = match (projected_revision, source.previous_revision) {
        (None, None) => true,
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    };
    if predecessor_matches {
        ProjectionStep::Project
    } else {
        ProjectionStep::Wait
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SourceScope<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_decision_rule(stream, capture, source, projected, result)
))]
pub fn projection_decision(
    stream: StreamScope<'_>,
    capture: SourceScope<'_>,
    source: ProjectionSource,
    projected: Option<u64>,
) -> Result<ProjectionStep, EvidenceError> {
    if !stream_contains_capture(stream, capture.owner, capture.sandbox, capture.revision) {
        return Err(EvidenceError::Corrupt);
    }
    Ok(projection_step(source, projected))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EventScope<'a> {
    pub stream: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub source: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OutboxFields<'a> {
    pub event_id: &'a str,
    pub scope: EventScope<'a>,
    pub part: i64,
    pub sequence: i64,
    pub format: i64,
    pub charge_disposition: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_outbox_rule(scope, part, previous, bytes, event_id, result)
))]
pub fn outbox_fields<'a>(
    scope: EventScope<'a>,
    part: i64,
    previous: u64,
    bytes: usize,
    event_id: Option<&'a str>,
) -> Result<OutboxFields<'a>, EvidenceError> {
    if !completeness_size_allowed(bytes) {
        return Err(EvidenceError::Corrupt);
    }
    let sequence = signed_storage(allocated_sequence(previous, 0, 0)?)?;
    let event_id = event_id.ok_or(EvidenceError::Corrupt)?;
    Ok(OutboxFields {
        event_id,
        scope,
        part,
        sequence,
        format: 1,
        charge_disposition: "nonbillable_shadow",
    })
}
