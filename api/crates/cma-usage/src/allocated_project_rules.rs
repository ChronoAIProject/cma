//! Admission and write order for the retained allocated usage projector.

use crate::{
    allocated_payload_rules::{payload_bindings, payload_fact_count, PayloadResourceFields},
    report_view_finish_rules::signed_count,
    usage_outbox_rules::same_outbox_text,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_project_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureIdentity<'a> {
    pub transaction: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub stream: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredCaptureIdentity<'a> {
    pub transaction: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub stream: Option<&'a str>,
    pub revision: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_identity_rule(stored, source, result)))]
pub fn capture_identity(stored: &StoredCaptureIdentity<'_>, source: &CaptureIdentity<'_>) -> bool {
    same_outbox_text(stored.transaction, Some(source.transaction))
        && same_outbox_text(stored.sandbox, Some(source.sandbox))
        && same_outbox_text(stored.owner, Some(source.owner))
        && same_outbox_text(stored.stream, Some(source.stream))
        && stored.revision.is_some()
        && stored.revision == signed_count(source.revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_is_pending_rule(complete, result)))]
pub fn capture_is_pending(complete: Option<bool>) -> Option<bool> {
    match complete {
        Some(value) => Some(!value),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionCoordinates<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub first: u64,
    pub last: u64,
    pub projected: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionSource<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub revision: u64,
    pub previous: Option<u64>,
    pub started: u64,
    pub ended: u64,
    pub source_gap: bool,
    pub running: bool,
    pub disk_gib: u32,
    pub bindings: PayloadResourceFields<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProjectionAdmission {
    Corrupt,
    Hold(&'static str),
    Wait,
    Project,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_admission_rule(stream, source, result)))]
pub fn projection_admission(
    stream: &ProjectionCoordinates<'_>,
    source: &ProjectionSource<'_>,
) -> ProjectionAdmission {
    if stream.owner != source.owner
        || stream.sandbox != source.sandbox
        || source.revision < stream.first
        || source.revision > stream.last
    {
        return ProjectionAdmission::Corrupt;
    }
    if source.source_gap {
        return ProjectionAdmission::Hold("source_gap");
    }
    if source.ended > source.started
        && payload_bindings(source.running, source.disk_gib, &source.bindings).is_none()
    {
        return ProjectionAdmission::Hold("binding_missing");
    }
    if stream.projected != source.previous {
        return ProjectionAdmission::Wait;
    }
    ProjectionAdmission::Project
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_cursor_rule(stored, result)))]
pub fn projection_cursor(stored: Option<i64>) -> Option<u64> {
    match stored {
        Some(value) if value >= 0 => Some(value as u64),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_part_rule(start, cursor, page_size, result)))]
pub fn projection_part(start: u64, cursor: u64, page_size: u64) -> Option<u64> {
    let first_minute = start / 60;
    let current_minute = cursor / 60;
    if current_minute < first_minute || page_size == 0 {
        return None;
    }
    let offset = current_minute - first_minute;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::arithmetic::div_mod::{lemma_fundamental_div_mod, lemma_mod_bound};
        let width = page_size as int;
        let position = offset as int;
        let page = position / width;
        let remainder = position % width;
        lemma_fundamental_div_mod(position, width);
        lemma_mod_bound(position, width);
        assert(page * width <= position < (page + 1) * width)
            by (nonlinear_arith)
            requires position == page * width + remainder, 0 <= remainder < width;
    }
    Some(offset / page_size)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProjectionWrite {
    Evidence,
    UsageOutbox,
    CaptureCursor,
    Stream,
    CompletenessFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionWrites {
    pub opening_part: Option<i64>,
    pub steps: [ProjectionWrite; 5],
    pub expected_cursor: u64,
    pub next_cursor: u64,
    pub complete: bool,
    pub projected_revision: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    projection_writes_rule(sequence, cursor, next, complete, revision, projected, &result),
))]
pub fn projection_writes(
    sequence: u64,
    cursor: u64,
    next: u64,
    complete: bool,
    revision: u64,
    projected: Option<u64>,
) -> ProjectionWrites {
    ProjectionWrites {
        opening_part: if sequence == 0 { Some(-1) } else { None },
        steps: [
            ProjectionWrite::Evidence,
            ProjectionWrite::UsageOutbox,
            ProjectionWrite::CaptureCursor,
            ProjectionWrite::Stream,
            ProjectionWrite::CompletenessFence,
        ],
        expected_cursor: cursor,
        next_cursor: next,
        complete,
        projected_revision: if complete { Some(revision) } else { projected },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_matched_rule(matched, result)))]
pub fn projection_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_payload_size_rule(size, result)))]
pub fn projection_payload_size(size: usize) -> bool {
    size <= 512 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_body_retry_rule(transient, duplicate, result)))]
pub fn projection_body_retry(transient: bool, duplicate: bool) -> bool {
    transient || duplicate
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_evidence_count_rule(facts, ids, result)))]
pub fn projection_evidence_count(facts: usize, ids: usize) -> Option<usize> {
    let pairs = payload_fact_count(facts, ids);
    if pairs > 0 {
        Some(pairs)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectCommit<E> {
    Committed,
    Retry,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_finish_rule(commit, projected, result)))]
pub fn projection_finish<E>(commit: ProjectCommit<E>, projected: bool) -> Option<Result<bool, E>> {
    match commit {
        ProjectCommit::Committed => Some(Ok(projected)),
        ProjectCommit::Retry => None,
        ProjectCommit::Failed(error) => Some(Err(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_delay_rule(attempt, result)))]
pub fn projection_delay(attempt: usize) -> Option<u64> {
    match attempt {
        1 => Some(25),
        2 => Some(50),
        3 => Some(100),
        4 => Some(200),
        _ => None,
    }
}
