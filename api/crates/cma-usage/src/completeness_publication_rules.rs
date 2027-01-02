//! Signed coordinates and retained head decisions for completeness publication.


use crate::{allocated_evidence::MAX_FACTS, completeness_contract::{Basis, Boundary, Coverage, Dimension}};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_millisecond_rule(seconds, result)
))]
pub fn completeness_millisecond(seconds: u64) -> Option<u64> {
    match seconds.checked_mul(1000) {
        Some(millis) if millis <= i64::MAX as u64 => Some(millis),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreviousCompleteness<'a> {
    pub semantic: Option<&'a str>,
    pub revision: Option<i64>,
    pub digest: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletenessStage<'a> {
    Same,
    Corrupt,
    Write {
        revision: u64,
        previous_digest: Option<&'a str>,
        insert_head: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_stage_head_rule(&previous, semantic, &result)
))]
pub fn completeness_stage_head<'a>(
    previous: Option<PreviousCompleteness<'a>>,
    semantic: &str,
) -> CompletenessStage<'a> {
    let Some(previous) = previous else {
        return CompletenessStage::Write {
            revision: 1,
            previous_digest: None,
            insert_head: true,
        };
    };
    if matches!(previous.semantic, Some(retained) if retained == semantic) {
        return CompletenessStage::Same;
    }
    let Some(revision) = previous.revision else {
        return CompletenessStage::Corrupt;
    };
    let Some(successor) = revision.checked_add(1) else {
        return CompletenessStage::Corrupt;
    };
    if successor < 0 {
        return CompletenessStage::Corrupt;
    }
    let Some(digest) = previous.digest else {
        return CompletenessStage::Corrupt;
    };
    CompletenessStage::Write {
        revision: successor as u64,
        previous_digest: Some(digest),
        insert_head: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_retained_digest_rule(retained, actual, result)
))]
pub fn completeness_retained_digest(retained: Option<&str>, actual: &str) -> bool {
    matches!(retained, Some(digest) if digest == actual)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_stage_size_rule(bytes, result)
))]
pub fn completeness_stage_size(bytes: usize) -> bool {
    bytes <= 512 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_fact_bucket_rule(candidates@, minute, result)
))]
pub fn completeness_fact_bucket(candidates: &[Option<&str>], minute: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= candidates.len(),
            forall |i: int| 0 <= i < index ==> !fact_bucket_matches(#[trigger] candidates@[i], minute),
        decreases candidates.len() - index,
    ))]
    while index < candidates.len() {
        if matches!(candidates[index], Some(candidate) if candidate == minute) {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FactExtent {
    Corrupt,
    Retry,
    Exact,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_fact_extent_rule(actual_start, actual_end, start, end, result)
))]
pub fn completeness_fact_extent(
    actual_start: Option<&str>,
    actual_end: Option<&str>,
    start: &str,
    end: &str,
) -> FactExtent {
    let Some(actual_start) = actual_start else {
        return FactExtent::Corrupt;
    };
    if actual_start != start {
        return FactExtent::Retry;
    }
    let Some(actual_end) = actual_end else {
        return FactExtent::Corrupt;
    };
    if actual_end != end {
        return FactExtent::Retry;
    }
    FactExtent::Exact
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleClaim<'a> {
    pub stream: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub start: u64,
    pub end: u64,
    pub cursor: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleCapture<'a> {
    pub stream: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub source_gap: bool,
    pub projection_hold: bool,
    pub start: u64,
    pub end: u64,
    pub next_second: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleSegment {
    Retry,
    Corrupt,
    Include { start: u64, end: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_lifecycle_segment_rule(claim, capture, result)
))]
pub fn completeness_lifecycle_segment(
    claim: &LifecycleClaim<'_>,
    capture: &LifecycleCapture<'_>,
) -> LifecycleSegment {
    let start = capture.start.max(claim.start);
    let end = capture.end.min(claim.end);
    if capture.source_gap
        || capture.projection_hold
        || capture.stream != claim.stream
        || capture.owner != claim.owner
        || capture.sandbox != claim.sandbox
        || start != claim.cursor
        || end <= start
    {
        return LifecycleSegment::Retry;
    }
    let Some(projected_through) = capture.next_second else {
        return LifecycleSegment::Corrupt;
    };
    if end > i64::MAX as u64 {
        return LifecycleSegment::Corrupt;
    }
    if projected_through < end as i64 {
        return LifecycleSegment::Retry;
    }
    LifecycleSegment::Include { start, end }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletenessResource<'a> {
    None,
    Compute { id: &'a str, generation: u64 },
    Home { id: &'a str, generation: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletenessBindings<'a> {
    pub compute: Option<&'a str>,
    pub compute_generation: Option<u64>,
    pub home: Option<&'a str>,
    pub home_generation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_resource_rule(dimension, running, disk_gib, bindings, result)
))]
pub fn completeness_resource<'a>(
    dimension: Dimension,
    running: bool,
    disk_gib: u32,
    bindings: &CompletenessBindings<'a>,
) -> CompletenessResource<'a> {
    if matches!(dimension, Dimension::Cpu | Dimension::Memory) && running {
        if let (Some(id), Some(generation)) = (bindings.compute, bindings.compute_generation) {
            return CompletenessResource::Compute { id, generation };
        }
    }
    if matches!(dimension, Dimension::Disk) && disk_gib > 0 {
        if let (Some(id), Some(generation)) = (bindings.home, bindings.home_generation) {
            return CompletenessResource::Home { id, generation };
        }
    }
    CompletenessResource::None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_coverage_rule(quality, quantity, result)
))]
pub fn completeness_coverage(quality: Option<&str>, quantity: Option<&str>) -> Option<Coverage> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("observed");
        reveal_strlit("partial");
        reveal_strlit("missing");
        reveal_strlit("estimated");
    }
    match quality {
        Some(value) if value == "observed" => match quantity {
            Some(value) if value == "0" => Some(Coverage::ObservedZero),
            Some(_) => Some(Coverage::Observed),
            None => None,
        },
        Some(value) if value == "partial" => Some(Coverage::Partial),
        Some(value) if value == "missing" => Some(Coverage::Missing),
        Some(value) if value == "estimated" => Some(Coverage::Estimated),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_quantity_coordinate_rule(basis, dimension, result)
))]
pub fn completeness_quantity_coordinate(basis: Basis, dimension: Dimension) -> (&'static str, &'static str) {
    let (label, allocated, measured) = match dimension {
        Dimension::Cpu => ("cpu", "sandbox_cpu_millis_seconds", "sandbox_cpu_core_nanoseconds_v1"),
        Dimension::Memory => ("memory", "sandbox_memory_mib_seconds", "sandbox_memory_working_set_byte_milliseconds_v1"),
        Dimension::Disk => ("disk", "sandbox_disk_gib_seconds", "sandbox_disk_used_byte_milliseconds_v1"),
    };
    (label, match basis { Basis::Allocated => allocated, Basis::Measured => measured })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_resources_present_rule(running, disk_gib, compute, home, result)
))]
pub fn completeness_resources_present<T>(
    running: bool,
    disk_gib: u32,
    compute: Option<&T>,
    home: Option<&T>,
) -> bool {
    (!running || compute.is_some()) && (disk_gib == 0 || home.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_statement_boundaries_rule(minute, start, end, result)
))]
pub fn completeness_statement_boundaries(
    minute: u64,
    start: u64,
    end: u64,
) -> Option<(Boundary, Boundary)> {
    let Some(minute_end) = minute.checked_add(60) else {
        return None;
    };
    let left = if start == minute { Boundary::Minute } else { Boundary::Birth };
    let right = if end == minute_end { Boundary::Minute } else { Boundary::Retirement };
    Some((left, right))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_fact_part_rule(minute, source_start, result)
))]
pub fn completeness_fact_part(minute: u64, source_start: u64) -> Option<u64> {
    match (minute / 60).checked_sub(source_start / 60) {
        Some(relative) => Some(relative / MAX_FACTS as u64),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_semantic_fields_rule(result)
))]
pub fn completeness_semantic_fields() -> [&'static str; 4] {
    ["statement_id", "revision", "previous_statement_digest", "positions"]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_projection_through_rule(actual, required, result)
))]
pub fn completeness_projection_through(actual: u64, required: u64) -> bool {
    actual >= required
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_projection_extent_rule(actual, end, result)
))]
pub fn completeness_projection_extent(actual: u64, end: u64) -> bool {
    actual == end
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_capture_capacity_rule(count, result)
))]
pub fn completeness_capture_capacity(count: usize) -> bool {
    count < crate::completeness_contract::MAX_ITEMS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completeness_prefix_namespace_rule(first, prior, expected, result)
))]
pub fn completeness_prefix_namespace(first: &str, prior: &str, expected: &str) -> bool {
    first == expected && prior == expected
}
