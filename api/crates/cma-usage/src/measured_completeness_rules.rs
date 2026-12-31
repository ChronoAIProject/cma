//! Retained custody decisions for measured completeness.
use crate::{
    completeness_contract::{Coverage, Dimension},
    completeness_outcomes::Outcome,
    completeness_publication_rules::{CompletenessBindings, CompletenessResource},
    measured_record_rules::{hex_nibble, measured_id},
    range::Range,
    sandbox_metrics::{BindingKind, ProofStatus},
    sandbox_usage_evidence::MeasuredQuality,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_completeness_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredSource<'a> {
    pub epoch: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredScopeCheck {
    pub source_matches: bool,
    pub clock_overflow: bool,
    pub next_minute: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_source_scope_rule(allocated, measured, minute, start, end, result)
))]
pub fn measured_source_scope(
    allocated: &MeasuredSource<'_>,
    measured: &MeasuredSource<'_>,
    minute: u64,
    start: u64,
    end: u64,
) -> MeasuredScopeCheck {
    let modulus = 18_446_744_073_709_551_616u128;
    let next_minute = ((minute as u128 + 60) % modulus) as u64;
    if allocated.epoch != measured.epoch
        || allocated.owner != measured.owner
        || allocated.sandbox != measured.sandbox
    {
        return MeasuredScopeCheck { source_matches: false, clock_overflow: false, next_minute };
    }
    let start_ms = minute as u128 * 1000;
    let start_overflow = start_ms > u64::MAX as u128;
    if start != (start_ms % modulus) as u64 {
        return MeasuredScopeCheck { source_matches: false, clock_overflow: start_overflow, next_minute };
    }
    let end_ms = next_minute as u128 * 1000;
    MeasuredScopeCheck {
        source_matches: end == (end_ms % modulus) as u64,
        clock_overflow: start_overflow || end_ms > u64::MAX as u128,
        next_minute,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredStageScope {
    SourceMismatch,
    TimelineChanged,
    Ready(Range),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_stage_scope_rule(allocated, measured, minute, bounds, revisions, captures, result)
))]
pub fn measured_stage_scope(
    allocated: &MeasuredSource<'_>,
    measured: &MeasuredSource<'_>,
    minute: u64,
    bounds: Range,
    revisions: usize,
    captures: usize,
) -> (MeasuredStageScope, bool) {
    let check = measured_source_scope(allocated, measured, minute, bounds.from, bounds.to);
    let stage = if !check.source_matches {
        MeasuredStageScope::SourceMismatch
    } else if revisions != captures {
        MeasuredStageScope::TimelineChanged
    } else {
        MeasuredStageScope::Ready(Range { from: minute, to: check.next_minute })
    };
    (stage, check.clock_overflow)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_stage_outcome_rule(stage, result)
))]
pub fn measured_stage_outcome(stage: MeasuredStageScope) -> Result<Range, Outcome<'static>> {
    match stage {
        MeasuredStageScope::SourceMismatch => Err(Outcome::Held("source_scope_mismatch")),
        MeasuredStageScope::TimelineChanged => Err(Outcome::Retry("timeline_count_changed")),
        MeasuredStageScope::Ready(bucket) => Ok(bucket),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredPublishPosition<'a> {
    pub revision: u64,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_publish_position_rule(mapping_revision, previous_digest, result)
))]
pub fn measured_publish_position(
    mapping_revision: i64,
    previous_digest: Option<&str>,
) -> Option<MeasuredPublishPosition<'_>> {
    if mapping_revision < 0 {
        return None;
    }
    let digest = previous_digest?;
    Some(MeasuredPublishPosition { revision: mapping_revision as u64, digest })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredHold<'a> {
    pub reason: Option<&'a str>,
    pub mapping_revision: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures newer_measured_hold_rule(retained, mapping_revision, result)
))]
pub fn newer_measured_hold(retained: &MeasuredHold<'_>, mapping_revision: i64) -> bool {
    retained.reason.is_some()
        && matches!(retained.mapping_revision, Some(revision) if revision > mapping_revision as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredHoldWrite<'a, T> {
    Skip,
    Corrupt,
    Stage { previous: T, reason: &'a str, revision: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_hold_write_rule(previous, hold, mapping_revision, result)
))]
pub fn measured_hold_write<T>(
    previous: Option<T>,
    hold: Option<&str>,
    mapping_revision: i64,
) -> MeasuredHoldWrite<'_, T> {
    let (Some(previous), Some(reason)) = (previous, hold) else {
        return MeasuredHoldWrite::Skip;
    };
    if mapping_revision < 0 {
        return MeasuredHoldWrite::Corrupt;
    }
    MeasuredHoldWrite::Stage { previous, reason, revision: mapping_revision as u64 }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures optional_measured_text_rule(left, right, result)
))]
pub fn optional_measured_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_resource_matches_rule(left, right, result)
))]
pub fn measured_resource_matches(left: &CompletenessBindings<'_>, right: &CompletenessBindings<'_>) -> bool {
    optional_measured_text(left.compute, right.compute)
        && left.compute_generation == right.compute_generation
        && optional_measured_text(left.home, right.home)
        && optional_measured_text(left.home_generation, right.home_generation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredHead<'a> {
    pub fact_id: &'a str,
    pub revision: u64,
    pub event: &'a str,
    pub digest: &'a str,
    pub evidence: &'a str,
    pub input_digest: &'a str,
    pub resource: CompletenessBindings<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_head_rule(queued, retained, result)
))]
pub fn measured_rebuild_head(queued: &MeasuredHead<'_>, retained: &MeasuredHead<'_>) -> bool {
    retained.fact_id == queued.fact_id
        && (retained.revision > queued.revision
            || (retained.revision == queued.revision
                && retained.event == queued.event
                && retained.digest == queued.digest
                && retained.evidence == queued.evidence
                && retained.input_digest == queued.input_digest
                && measured_resource_matches(&retained.resource, &queued.resource)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_any_contains_rule(intervals@, cell, result)
))]
pub fn measured_any_contains(intervals: &[Range], cell: Range) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= intervals.len(),
            forall |i: int| 0 <= i < index ==> !encloses_cell(#[trigger] intervals@[i], cell),
        decreases intervals.len() - index,
    ))]
    while index < intervals.len() {
        let interval = intervals[index];
        if interval.from <= cell.from && cell.to <= interval.to {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_residual_cell_rule(physical@, lifecycle@, bucket, cell, result)
))]
pub fn measured_residual_cell(
    physical: &[Range],
    lifecycle: &[Range],
    bucket: Range,
    cell: Range,
) -> bool {
    cell.from >= bucket.from && cell.to <= bucket.to && cell.from != cell.to
        && measured_any_contains(physical, cell) && !measured_any_contains(lifecycle, cell)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredManifestScope<'a> {
    pub version: u8,
    pub hold: Option<&'a str>,
    pub minute: u64,
    pub stream: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub owner: &'a str,
    pub namespace: &'a str,
    pub resource: CompletenessBindings<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredRebuildScope<'a> {
    pub minute: u64,
    pub stream: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub owner: &'a str,
    pub namespace: &'a str,
    pub resource: CompletenessBindings<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_manifest_scope_rule(manifest, target, result)
))]
pub fn measured_manifest_scope(
    manifest: &MeasuredManifestScope<'_>,
    target: &MeasuredRebuildScope<'_>,
) -> bool {
    manifest.version == 1
        && manifest.hold.is_none()
        && manifest.minute == target.minute
        && manifest.stream == target.stream
        && manifest.source == target.source
        && manifest.epoch == target.epoch
        && manifest.owner == target.owner
        && manifest.namespace == target.namespace
        && measured_resource_matches(&manifest.resource, &target.resource)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revision.requires((capture,)), digest.requires((capture,))
    ensures measured_capture_digest_rule(capture, stored_revision, stored_digest, revision, digest, result)
))]
pub fn measured_capture_digest<'a, Capture, Error, Revision, Digest>(
    capture: &'a Capture,
    stored_revision: u64,
    stored_digest: &str,
    revision: Revision,
    digest: Digest,
) -> Result<bool, Error>
where
    Revision: FnOnce(&'a Capture) -> u64,
    Digest: FnOnce(&'a Capture) -> Result<String, Error>,
{
    if revision(capture) != stored_revision {
        return Ok(false);
    }
    match digest(capture) {
        Ok(observed) => Ok(observed.as_str() == stored_digest),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires bucket.from <= bucket.to, bucket.to as int - bucket.from as int <= 60
    ensures measured_residual_ranges_rule(physical@, lifecycle@, bucket, result@)
))]
pub fn measured_residual_ranges(
    physical: &[Range],
    lifecycle: &[Range],
    bucket: Range,
) -> Vec<Range> {
    let mut result = Vec::new();
    let mut cursor = bucket.from;
    let mut open = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bucket.from <= cursor <= bucket.to,
            measured_residual_prefix(physical@, lifecycle@, bucket, result@, open, cursor),
        decreases bucket.to - cursor,
    ))]
    loop {
        let at_end = cursor >= bucket.to;
        let residual = !at_end
            && measured_residual_cell(physical, lifecycle, bucket, Range { from: cursor, to: cursor + 1 });
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost preceding_ranges = result@;
            let ghost preceding_open = open;
        }
        if residual {
            if open.is_none() {
                open = Some(cursor);
            }
        } else if let Some(from) = open {
            let added = Range { from, to: cursor };
            result.push(added);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn closed_run_after_push(previous: Seq<Range>, left: u64, added: Range, next: Seq<Range>)
                    requires
                        next == previous.push(added),
                        residual_committed(previous, left, added.to),
                        left <= added.from < added.to,
                        previous.len() > 0 ==> previous.last().to < added.from,
                    ensures
                        residual_committed(next, left, added.to),
                        forall |second: int| (#[trigger] contains_second(next, second))
                            == (contains_second(previous, second) || added.from <= second < added.to),
                {
                    assert forall |i: int| 0 <= i < next.len()
                        implies left <= (#[trigger] next[i]).from < next[i].to <= added.to by {
                        if i < previous.len() {
                            assert(next[i] == previous[i]);
                        }
                    }
                    assert forall |i: int| 0 < i < next.len()
                        implies next[i - 1].to < (#[trigger] next[i]).from by {
                        if i < previous.len() {
                            assert(next[i] == previous[i]);
                            assert(next[i - 1] == previous[i - 1]);
                        } else {
                            assert(next[i - 1] == previous.last());
                        }
                    }
                    assert forall |second: int| (#[trigger] contains_second(next, second))
                        == (contains_second(previous, second) || added.from <= second < added.to) by {
                        if contains_second(previous, second) {
                            let i = choose |i: int| 0 <= i < previous.len()
                                && (#[trigger] previous[i]).from <= second && second < previous[i].to;
                            assert(next[i] == previous[i]);
                            assert(exists |j: int| 0 <= j < next.len()
                                && (#[trigger] next[j]).from <= second && second < next[j].to);
                        }
                        if added.from <= second < added.to {
                            assert(next[previous.len() as int] == added);
                            assert(exists |j: int| 0 <= j < next.len()
                                && (#[trigger] next[j]).from <= second && second < next[j].to);
                        }
                        if contains_second(next, second) && !(added.from <= second < added.to) {
                            let i = choose |i: int| 0 <= i < next.len()
                                && (#[trigger] next[i]).from <= second && second < next[i].to;
                            assert(i < previous.len());
                            assert(next[i] == previous[i]);
                        }
                    }
                }
                closed_run_after_push(preceding_ranges, bucket.from, added, result@);
            }
            open = None;
        }
        if at_end {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |second: int| bucket.from <= second < cursor
                    implies (#[trigger] measured_residual_second(physical@, lifecycle@, second))
                        == contains_second(result@, second) by {
                    if preceding_open is Some {
                        assert(contains_second(result@, second) == (contains_second(preceding_ranges, second)
                            || preceding_open.unwrap() <= second < cursor));
                    }
                }
            }
            return result;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!contains_second(preceding_ranges, cursor as int)) by {
                if contains_second(preceding_ranges, cursor as int) {
                    let i = choose |i: int| 0 <= i < preceding_ranges.len()
                        && (#[trigger] preceding_ranges[i]).from <= cursor
                        && cursor < preceding_ranges[i].to;
                    assert(preceding_ranges[i].to <= cursor);
                }
            }
            assert(residual == measured_residual_second(physical@, lifecycle@, cursor as int));
            assert forall |second: int| bucket.from <= second <= cursor
                implies (#[trigger] measured_residual_second(physical@, lifecycle@, second))
                    == (contains_second(result@, second) || (open matches Some(from) && from <= second)) by {
                if !residual && preceding_open is Some {
                    assert(contains_second(result@, second) == (contains_second(preceding_ranges, second)
                        || preceding_open.unwrap() <= second < cursor));
                }
            }
        }
        cursor += 1;
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_metric_quality_rule(quality, quantity, result)
))]
pub fn measured_metric_quality(quality: MeasuredQuality, quantity: Option<&str>) -> Coverage {
    match quality {
        MeasuredQuality::Observed if matches!(quantity, Some(value) if value == "0") =>
            Coverage::ObservedZero,
        MeasuredQuality::Observed => Coverage::Observed,
        MeasuredQuality::Partial => Coverage::Partial,
        MeasuredQuality::Missing => Coverage::Missing,
        MeasuredQuality::Estimated => Coverage::Estimated,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_binding_kind_rule(dimension, result)
))]
pub fn measured_binding_kind(dimension: Dimension) -> BindingKind {
    match dimension {
        Dimension::Cpu | Dimension::Memory => BindingKind::Compute,
        Dimension::Disk => BindingKind::Home,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredBindingScope<'a> {
    pub kind: BindingKind,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_binding_scope_rule(actual, expected, result)
))]
pub fn measured_binding_scope(actual: &MeasuredBindingScope<'_>, expected: &MeasuredBindingScope<'_>) -> bool {
    let same_kind = matches!((actual.kind, expected.kind),
        (BindingKind::Compute, BindingKind::Compute) | (BindingKind::Home, BindingKind::Home));
    same_kind && actual.sandbox == expected.sandbox && actual.owner == expected.owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_physical_binding_rule(actual, expected, proof, result)
))]
pub fn measured_physical_binding(
    actual: &MeasuredBindingScope<'_>, expected: &MeasuredBindingScope<'_>, proof: ProofStatus,
) -> bool {
    measured_binding_scope(actual, expected) && matches!(proof, ProofStatus::Verified)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredBindingRevision<'a> {
    pub scope: MeasuredBindingScope<'a>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_binding_revisions_rule(entries@, expected, result@)
))]
pub fn measured_binding_revisions(
    entries: &[MeasuredBindingRevision<'_>],
    expected: &MeasuredBindingScope<'_>,
) -> Vec<u64> {
    let mut revisions = Vec::new();
    let mut seen = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant seen <= entries.len(),
            strictly_ordered_revisions(revisions@),
            forall |value: u64| (#[trigger] revisions@.contains(value))
                == selected_binding_revision(entries@, expected, seen as int, value),
        decreases entries.len() - seen,
    ))]
    while seen < entries.len() {
        let entry = &entries[seen];
        let revision = entry.revision;
        let selected = measured_binding_scope(&entry.scope, expected);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = revisions@; }
        if selected {
            let mut at = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant at <= revisions.len(), revisions@ == previous,
                    forall |i: int| 0 <= i < at ==> #[trigger] previous[i] < revision,
                decreases revisions.len() - at,
            ))]
            while at < revisions.len() && revisions[at] < revision {
                at += 1;
            }
            if at == revisions.len() || revisions[at] != revision {
                revisions.insert(at, revision);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let next = revisions@;
                    assert forall |i: int, j: int| 0 <= i < j < next.len()
                        implies (#[trigger] next[i]) < (#[trigger] next[j]) by {
                        if j < at {
                            assert(next[i] == previous[i] && next[j] == previous[j]);
                        } else if j == at {
                            assert(next[i] == previous[i] && next[j] == revision);
                        } else if i < at {
                            assert(next[i] == previous[i] && next[j] == previous[j - 1]);
                            assert(i < j - 1);
                        } else if i == at {
                            assert(next[i] == revision && next[j] == previous[j - 1]);
                            assert(at < previous.len() && revision < previous[at as int]);
                            if at < j - 1 {
                                assert(previous[at as int] < previous[j - 1]);
                            }
                        } else {
                            assert(next[i] == previous[i - 1] && next[j] == previous[j - 1]);
                        }
                    }
                    assert forall |value: u64| (#[trigger] next.contains(value))
                        == (previous.contains(value) || value == revision) by {
                        if next.contains(value) {
                            let i = choose |i: int| 0 <= i < next.len() && (#[trigger] next[i]) == value;
                            if i < at {
                                assert(next[i] == previous[i]);
                                assert(previous.contains(value));
                            } else if i > at {
                                assert(next[i] == previous[i - 1]);
                                assert(previous.contains(value));
                            }
                        }
                        if previous.contains(value) {
                            let i = choose |i: int| 0 <= i < previous.len() && (#[trigger] previous[i]) == value;
                            if i < at {
                                assert(next[i] == previous[i]);
                            } else {
                                assert(next[i + 1] == previous[i]);
                            }
                            assert(next.contains(value));
                        }
                        if value == revision {
                            assert(next[at as int] == value);
                            assert(next.contains(value));
                        }
                    }
                }
            } else {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(previous.contains(revision)); }
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |value: u64| (#[trigger] revisions@.contains(value))
                == selected_binding_revision(entries@, expected, seen as int + 1, value) by {
                assert(revisions@.contains(value) == (previous.contains(value) || selected && value == revision));
                if selected_binding_revision(entries@, expected, seen as int + 1, value) {
                    let i = choose |i: int| 0 <= i < seen as int + 1 && i < entries@.len()
                        && (#[trigger] entries@[i]).revision == value
                        && measured_binding_scope_rule(&entries@[i].scope, expected, true);
                    if i == seen {
                        assert(selected && value == revision);
                    } else {
                        assert(selected_binding_revision(entries@, expected, seen as int, value));
                    }
                }
                if selected && value == revision {
                    assert(entries@[seen as int].revision == value);
                    assert(selected_binding_revision(entries@, expected, seen as int + 1, value));
                }
                if previous.contains(value) {
                    let i = choose |i: int| 0 <= i < seen && i < entries@.len()
                        && (#[trigger] entries@[i]).revision == value
                        && measured_binding_scope_rule(&entries@[i].scope, expected, true);
                    assert(0 <= i < seen as int + 1);
                    assert(selected_binding_revision(entries@, expected, seen as int + 1, value));
                }
            }
        }
        seen += 1;
    }
    revisions
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_selected_resource_rule(dimension, fields, result)
))]
pub fn measured_selected_resource<'a>(
    dimension: Dimension,
    fields: &CompletenessBindings<'a>,
) -> CompletenessResource<'a> {
    match dimension {
        Dimension::Cpu | Dimension::Memory => match (fields.compute, fields.compute_generation) {
            (Some(id), Some(generation)) => CompletenessResource::Compute { id, generation },
            _ => CompletenessResource::None,
        },
        Dimension::Disk => match (fields.home, fields.home_generation) {
            (Some(id), Some(generation)) => CompletenessResource::Home { id, generation },
            _ => CompletenessResource::None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_same_contribution_rule(selected, id, generation, result)
))]
pub fn measured_same_contribution(
    selected: Option<(&str, &str)>, id: &str, generation: &str,
) -> bool {
    matches!(selected, Some((expected_id, expected_generation))
        if expected_id == id && expected_generation == generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_metric_slots_rule(result@)
))]
pub fn measured_metric_slots() -> [(Dimension, usize); 3] {
    [(Dimension::Cpu, 0), (Dimension::Memory, 1), (Dimension::Disk, 2)]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredContribution<'a> {
    pub dimension: Dimension,
    pub id: &'a str,
    pub generation: &'a str,
    pub interval_ms: Range,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredContributionAction {
    Skip,
    Hold,
    Update(Range),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_contribution_plan_rule(dimension, existing, selected, result)
))]
pub fn measured_contribution_plan(
    dimension: Dimension,
    existing: &MeasuredContribution<'_>,
    selected: Option<(&str, &str)>,
) -> MeasuredContributionAction {
    if !matches!(
        (dimension, existing.dimension),
        (Dimension::Cpu, Dimension::Cpu)
            | (Dimension::Memory, Dimension::Memory)
            | (Dimension::Disk, Dimension::Disk)
    ) {
        return MeasuredContributionAction::Skip;
    }
    if !measured_same_contribution(selected, existing.id, existing.generation) {
        return MeasuredContributionAction::Hold;
    }
    MeasuredContributionAction::Update(Range {
        from: existing.interval_ms.from / 1000,
        to: existing.interval_ms.to / 1000,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_extent_millis_rule(existing@, residual@, result)
))]
pub fn measured_extent_millis(existing: &[Range], residual: &[Range]) -> Option<u64> {
    let mut seconds = 0u64;
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(existing@.skip(0) =~= existing@); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= existing.len(),
            seconds as nat + measured_range_seconds(existing@.skip(index as int))
                == measured_range_seconds(existing@),
        decreases existing.len() - index,
    ))]
    while index < existing.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let remaining = existing@.skip(index as int);
            assert(remaining.first() == existing@[index as int]);
            assert(remaining.drop_first() =~= existing@.skip(index as int + 1));
            reveal_with_fuel(measured_range_seconds, 1);
        }
        seconds = seconds.checked_add(existing[index].seconds())?;
        index += 1;
    }
    index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(residual@.skip(0) =~= residual@); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= residual.len(),
            seconds as nat + measured_range_seconds(residual@.skip(index as int))
                == measured_range_seconds(existing@) + measured_range_seconds(residual@),
        decreases residual.len() - index,
    ))]
    while index < residual.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let remaining = residual@.skip(index as int);
            assert(remaining.first() == residual@[index as int]);
            assert(remaining.drop_first() =~= residual@.skip(index as int + 1));
            reveal_with_fuel(measured_range_seconds, 1);
        }
        seconds = seconds.checked_add(residual[index].seconds())?;
        index += 1;
    }
    seconds.checked_mul(1000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_extent_matches_rule(retained, measured, result)
))]
pub fn measured_extent_matches(retained: &str, measured: &str) -> bool {
    retained == measured
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredRecordRead<T> {
    AllocatedStatement(Option<T>),
    FrozenFact(Option<T>),
    ResidualResource(Option<T>),
    RetainedManifest(Option<T>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_record_ready_rule(record, result)
))]
pub fn measured_record_ready<T>(record: MeasuredRecordRead<T>) -> Result<T, Outcome<'static>> {
    let (value, absent) = match record {
        MeasuredRecordRead::AllocatedStatement(value) => (value, "allocated_statement_pending"),
        MeasuredRecordRead::FrozenFact(value) => (value, "measured_manifest_missing"),
        MeasuredRecordRead::ResidualResource(value) => (value, "residual_resource_missing"),
        MeasuredRecordRead::RetainedManifest(value) => (value, "retained_manifest_pending"),
    };
    match value {
        Some(value) => Ok(value),
        None => Err(Outcome::Retry(absent)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_refresh_wait_rule(retained, result)
))]
pub fn measured_refresh_wait<T>(retained: Option<T>) -> Option<Outcome<'static>> {
    if retained.is_some() {
        Some(Outcome::Retry("refresh_hold_pending"))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredRebuildWrite {
    Delete,
    Upsert { delay_ms: i64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_write_rule(outcome, result)
))]
pub fn measured_rebuild_write(outcome: Outcome<'_>) -> MeasuredRebuildWrite {
    if let Outcome::Retry(_) = outcome {
        MeasuredRebuildWrite::Upsert { delay_ms: 60_000 }
    } else {
        MeasuredRebuildWrite::Delete
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredRebuildCoordinate<'a> {
    Unavailable,
    Corrupt,
    Ready { source: &'a str, minute: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_coordinate_rule(source, minute, result)
))]
pub fn measured_rebuild_coordinate(
    source: Option<&str>,
    minute: Option<i64>,
) -> MeasuredRebuildCoordinate<'_> {
    let (Some(source), Some(minute)) = (source, minute) else {
        return MeasuredRebuildCoordinate::Unavailable;
    };
    if minute < 0 {
        return MeasuredRebuildCoordinate::Unavailable;
    }
    let minute = minute as u64;
    if !measured_id(source) || minute % 60 != 0 {
        return MeasuredRebuildCoordinate::Corrupt;
    }
    MeasuredRebuildCoordinate::Ready { source, minute }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_key_rule(namespace_digest, source, minute, result@)
))]
pub fn measured_rebuild_key(namespace_digest: &str, source: &str, minute: u64) -> String {
    let mut key = namespace_digest.to_owned();
    key.push('/');
    key.push_str(source);
    key.push('/');
    let mut index = 0u32;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 16,
            key@.len() == measured_rebuild_key_prefix(namespace_digest, source).len() + index,
            key@.take(measured_rebuild_key_prefix(namespace_digest, source).len() as int)
                == measured_rebuild_key_prefix(namespace_digest, source),
            forall |i: int| measured_rebuild_key_prefix(namespace_digest, source).len() <= i < key@.len()
                ==> #[trigger] key@[i] == measured_rebuild_digit(
                    minute, (i - measured_rebuild_key_prefix(namespace_digest, source).len()) as u32),
        decreases 16 - index,
    ))]
    while index < 16 {
        let shift = (15 - index) * 4;
        let low = (minute >> shift) & 15;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(((minute >> shift) & 15u64) < 16u64) by(bit_vector);
        }
        key.push(hex_nibble(low as u8) as char);
        index += 1;
    }
    key
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_stored_key_rule(fields, stored, expected, result)
))]
pub fn measured_rebuild_stored_key(fields: usize, stored: Option<&str>, expected: &str) -> bool {
    fields == 1 && matches!(stored, Some(value) if value == expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredRebuildScan {
    pub lower_suffix: &'static str,
    pub upper_suffix: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_scan_rule(enabled, result)
))]
pub fn measured_rebuild_scan(enabled: bool) -> Option<MeasuredRebuildScan> {
    if !enabled {
        return None;
    }
    Some(MeasuredRebuildScan { lower_suffix: "/", upper_suffix: "0" })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_rebuild_finish_rule(work, release, result)
))]
pub fn measured_rebuild_finish<E>(work: Result<(), E>, release: Result<(), E>) -> Result<(), E> {
    match work {
        Err(error) => Err(error),
        Ok(()) => release,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires 0 <= delay_ms,
    ensures measured_rebuild_due_rule(now, delay_ms, result)
))]
pub fn measured_rebuild_due(now: i64, delay_ms: i64) -> (i64, bool) {
    let due = now as i128 + delay_ms as i128;
    if due > i64::MAX as i128 {
        ((due - 18_446_744_073_709_551_616_i128) as i64, true)
    } else {
        (due as i64, false)
    }
}
