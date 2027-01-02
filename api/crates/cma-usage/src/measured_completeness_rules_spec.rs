use crate::measured_record_rules::measured_id_rule;
pub use crate::measured_record_rules::measured_id_byte;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn measured_source_identity(allocated: &MeasuredSource<'_>, measured: &MeasuredSource<'_>) -> bool {
    allocated.epoch@ == measured.epoch@ && allocated.owner@ == measured.owner@
        && allocated.sandbox@ == measured.sandbox@
}

pub open spec fn measured_wrapped_minute(minute: u64) -> int {
    (minute as int + 60) % 18_446_744_073_709_551_616
}

pub open spec fn measured_source_bounds(
    allocated: &MeasuredSource<'_>, measured: &MeasuredSource<'_>, minute: u64, start: u64, end: u64,
) -> (bool, bool) {
    let modulus = 18_446_744_073_709_551_616;
    let same = measured_source_identity(allocated, measured);
    let first = minute as int * 1000;
    let last = measured_wrapped_minute(minute) * 1000;
    let start_matches = start as int == first % modulus;
    (
        same && start_matches && end as int == last % modulus,
        same && (first > u64::MAX || (start_matches && last > u64::MAX)),
    )
}

pub open spec fn measured_source_scope_rule(
    allocated: &MeasuredSource<'_>, measured: &MeasuredSource<'_>,
    minute: u64, start: u64, end: u64, result: MeasuredScopeCheck,
) -> bool {
    let bounds = measured_source_bounds(allocated, measured, minute, start, end);
    result.source_matches == bounds.0 && result.clock_overflow == bounds.1
        && result.next_minute as int == measured_wrapped_minute(minute)
}

pub open spec fn measured_stage_scope_rule(
    allocated: &MeasuredSource<'_>, measured: &MeasuredSource<'_>,
    minute: u64, bounds: Range, revisions: usize, captures: usize, result: (MeasuredStageScope, bool),
) -> bool {
    let (same, overflow) = measured_source_bounds(allocated, measured, minute, bounds.from, bounds.to);
    &&& result.1 == overflow
    &&& (result.0 is SourceMismatch) == !same
    &&& (result.0 is TimelineChanged) == (same && revisions != captures)
    &&& (result.0 matches MeasuredStageScope::Ready(bucket) ==>
        same && revisions == captures && bucket.from == minute && bucket.to as int == measured_wrapped_minute(minute))
}

pub open spec fn measured_stage_outcome_rule(
    stage: MeasuredStageScope, result: Result<Range, Outcome<'static>>,
) -> bool {
    match result {
        Ok(bucket) => stage == MeasuredStageScope::Ready(bucket),
        Err(Outcome::Held(reason)) => stage is SourceMismatch && reason@ == "source_scope_mismatch"@,
        Err(Outcome::Retry(reason)) => stage is TimelineChanged && reason@ == "timeline_count_changed"@,
        _ => false,
    }
}

pub open spec fn measured_publish_position_rule(
    mapping_revision: i64, previous_digest: Option<&str>, result: Option<MeasuredPublishPosition<'_>>,
) -> bool {
    result.is_some() == (mapping_revision >= 0 && previous_digest.is_some())
        && (result matches Some(position) ==> position.revision as int == mapping_revision as int
            && Some(position.digest) == previous_digest)
}

pub open spec fn newer_measured_hold_rule(retained: &MeasuredHold<'_>, mapping_revision: i64, result: bool) -> bool {
    result == (retained.reason.is_some()
        && (retained.mapping_revision matches Some(revision) && revision > mapping_revision as u64))
}

pub open spec fn measured_hold_write_rule<T>(
    previous: Option<T>, hold: Option<&str>, mapping_revision: i64, result: MeasuredHoldWrite<'_, T>,
) -> bool {
    let should_stage = previous.is_some() && hold.is_some();
    &&& (result is Skip) == !should_stage
    &&& (result is Corrupt) == (should_stage && mapping_revision < 0)
    &&& (result matches MeasuredHoldWrite::Stage { previous: retained, reason, revision } ==>
        should_stage && mapping_revision >= 0 && Some(retained) == previous && Some(reason) == hold
            && revision as int == mapping_revision as int)
}

pub open spec fn optional_measured_text_rule(left: Option<&str>, right: Option<&str>, result: bool) -> bool {
    result == match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => a@ == b@,
        _ => false,
    }
}

pub open spec fn measured_resource_matches_rule(
    left: &CompletenessBindings<'_>, right: &CompletenessBindings<'_>, result: bool,
) -> bool {
    result == (optional_measured_text_rule(left.compute, right.compute, true)
        && left.compute_generation == right.compute_generation
        && optional_measured_text_rule(left.home, right.home, true)
        && optional_measured_text_rule(left.home_generation, right.home_generation, true))
}

pub open spec fn measured_head_same(left: &MeasuredHead<'_>, right: &MeasuredHead<'_>) -> bool {
    left.fact_id@ == right.fact_id@
        && left.revision == right.revision
        && left.event@ == right.event@
        && left.digest@ == right.digest@
        && left.evidence@ == right.evidence@
        && left.input_digest@ == right.input_digest@
        && measured_resource_matches_rule(&left.resource, &right.resource, true)
}

pub open spec fn measured_rebuild_head_rule(queued: &MeasuredHead<'_>, retained: &MeasuredHead<'_>, result: bool) -> bool {
    result == (measured_head_same(queued, retained)
        || (queued.fact_id@ == retained.fact_id@ && queued.revision < retained.revision))
}


pub open spec fn encloses_cell(interval: Range, cell: Range) -> bool {
    interval.from <= cell.from && cell.to <= interval.to
}

pub open spec fn measured_any_contains_rule(intervals: Seq<Range>, cell: Range, result: bool) -> bool {
    result == (exists |i: int| 0 <= i < intervals.len() && encloses_cell(#[trigger] intervals[i], cell))
}

pub open spec fn measured_residual_cell_rule(
    physical: Seq<Range>, lifecycle: Seq<Range>, bucket: Range, cell: Range, result: bool,
) -> bool {
    result == (encloses_cell(bucket, cell) && cell.from != cell.to
        && measured_any_contains_rule(physical, cell, true)
        && measured_any_contains_rule(lifecycle, cell, false))
}

pub open spec fn measured_manifest_scope_rule(
    manifest: &MeasuredManifestScope<'_>, target: &MeasuredRebuildScope<'_>, result: bool,
) -> bool {
    result == (manifest.version == 1 && manifest.hold.is_none() && manifest.minute == target.minute
        && manifest.stream@ == target.stream@ && manifest.source@ == target.source@
        && manifest.epoch@ == target.epoch@ && manifest.owner@ == target.owner@
        && manifest.namespace@ == target.namespace@
        && measured_resource_matches_rule(&manifest.resource, &target.resource, true))
}

#[verifier::prophetic]
pub open spec fn measured_capture_digest_rule<'a, Capture, Error, Revision, Digest>(
    capture: &'a Capture,
    stored_revision: u64,
    stored_digest: &str,
    revision: Revision,
    digest: Digest,
    result: Result<bool, Error>,
) -> bool
where
    Revision: FnOnce(&'a Capture) -> u64,
    Digest: FnOnce(&'a Capture) -> Result<String, Error>,
{
    exists |observed_revision: u64| #[trigger] revision.ensures((capture,), observed_revision)
        && if observed_revision != stored_revision {
            result == Ok(false)
        } else {
            exists |observed: Result<String, Error>| #[trigger] digest.ensures((capture,), observed)
                && match observed {
                    Ok(text) => result == Ok(text@ == stored_digest@),
                    Err(error) => result == Err(error),
                }
        }
}

pub open spec fn contains_second(intervals: Seq<Range>, second: int) -> bool {
    exists |i: int| 0 <= i < intervals.len()
        && (#[trigger] intervals[i]).from <= second && second < intervals[i].to
}

pub open spec fn measured_residual_second(physical: Seq<Range>, lifecycle: Seq<Range>, second: int) -> bool {
    contains_second(physical, second) && !contains_second(lifecycle, second)
}

pub open spec fn residual_committed(result: Seq<Range>, left: u64, through: u64) -> bool {
    &&& forall |i: int| 0 <= i < result.len()
        ==> left <= (#[trigger] result[i]).from < result[i].to <= through
    &&& forall |i: int| 0 < i < result.len()
        ==> result[i - 1].to < (#[trigger] result[i]).from
}

pub open spec fn measured_residual_prefix(
    physical: Seq<Range>, lifecycle: Seq<Range>, bucket: Range,
    result: Seq<Range>, open: Option<u64>, cursor: u64,
) -> bool {
    &&& residual_committed(result, bucket.from, cursor)
    &&& (open matches Some(from) ==> bucket.from <= from < cursor)
    &&& (result.len() > 0 ==> result.last().to < (match open { Some(from) => from, None => cursor }))
    &&& forall |second: int| bucket.from <= second < cursor
        ==> (#[trigger] measured_residual_second(physical, lifecycle, second))
            == (contains_second(result, second) || (open matches Some(from) && from <= second))
}

pub open spec fn measured_residual_ranges_rule(
    physical: Seq<Range>, lifecycle: Seq<Range>, bucket: Range, result: Seq<Range>,
) -> bool {
    &&& residual_committed(result, bucket.from, bucket.to)
    &&& forall |second: int| bucket.from <= second < bucket.to
        ==> (#[trigger] measured_residual_second(physical, lifecycle, second))
            == contains_second(result, second)
}


pub open spec fn measured_metric_quality_rule(quality: MeasuredQuality, quantity: Option<&str>, result: Coverage) -> bool {
    let zero = quantity matches Some(value) && value@ == "0"@;
    match result {
        Coverage::ObservedZero => quality is Observed && zero,
        Coverage::Observed => quality is Observed && !zero,
        Coverage::Partial => quality is Partial,
        Coverage::Missing => quality is Missing,
        Coverage::Estimated => quality is Estimated,
        Coverage::Unresolved => false,
    }
}

pub open spec fn measured_binding_kind_rule(dimension: Dimension, result: BindingKind) -> bool {
    (result is Home) == (dimension is Disk)
}

pub open spec fn measured_binding_scope_rule(
    actual: &MeasuredBindingScope<'_>, expected: &MeasuredBindingScope<'_>, result: bool,
) -> bool {
    result == (actual.kind == expected.kind && actual.sandbox@ == expected.sandbox@
        && actual.owner@ == expected.owner@)
}

pub open spec fn measured_physical_binding_rule(
    actual: &MeasuredBindingScope<'_>, expected: &MeasuredBindingScope<'_>, proof: ProofStatus, result: bool,
) -> bool {
    result == (measured_binding_scope_rule(actual, expected, true) && proof is Verified)
}

pub open spec fn strictly_ordered_revisions(revisions: Seq<u64>) -> bool {
    forall |i: int, j: int| 0 <= i < j < revisions.len()
        ==> (#[trigger] revisions[i]) < (#[trigger] revisions[j])
}

pub open spec fn selected_binding_revision(
    entries: Seq<MeasuredBindingRevision<'_>>, expected: &MeasuredBindingScope<'_>, seen: int,
    revision: u64,
) -> bool {
    exists |i: int| 0 <= i < seen && i < entries.len()
        && (#[trigger] entries[i]).revision == revision
        && measured_binding_scope_rule(&entries[i].scope, expected, true)
}

pub open spec fn measured_binding_revisions_rule(
    entries: Seq<MeasuredBindingRevision<'_>>, expected: &MeasuredBindingScope<'_>, result: Seq<u64>,
) -> bool {
    strictly_ordered_revisions(result)
        && forall |revision: u64| (#[trigger] result.contains(revision))
            == selected_binding_revision(entries, expected, entries.len() as int, revision)
}

pub open spec fn measured_selected_resource_rule(
    dimension: Dimension, fields: &CompletenessBindings<'_>, result: CompletenessResource<'_>,
) -> bool {
    let compute = !(dimension is Disk) && fields.compute.is_some() && fields.compute_generation.is_some();
    let home = dimension is Disk && fields.home.is_some() && fields.home_generation.is_some();
    &&& (result is Compute) == compute
    &&& (result is Home) == home
    &&& (result matches CompletenessResource::Compute { id, generation } ==>
        id@ == fields.compute.unwrap()@ && generation == fields.compute_generation.unwrap())
    &&& (result matches CompletenessResource::Home { id, generation } ==>
        id@ == fields.home.unwrap()@ && generation@ == fields.home_generation.unwrap()@)
}

pub open spec fn measured_same_contribution_rule(
    selected: Option<(&str, &str)>, id: &str, generation: &str, result: bool,
) -> bool {
    result == (selected matches Some((expected_id, expected_generation))
        && expected_id@ == id@ && expected_generation@ == generation@)
}

pub open spec fn measured_metric_slots_rule(result: Seq<(Dimension, usize)>) -> bool {
    result == seq![(Dimension::Cpu, 0usize), (Dimension::Memory, 1usize), (Dimension::Disk, 2usize)]
}

pub open spec fn measured_contribution_plan_rule(
    dimension: Dimension, existing: &MeasuredContribution<'_>, selected: Option<(&str, &str)>,
    result: MeasuredContributionAction,
) -> bool {
    let applicable = dimension == existing.dimension;
    let same_resource = measured_same_contribution_rule(selected, existing.id, existing.generation, true);
    &&& (result is Skip) == !applicable
    &&& (result is Hold) == (applicable && !same_resource)
    &&& (result matches MeasuredContributionAction::Update(seconds) ==>
        applicable && same_resource && seconds.from == existing.interval_ms.from / 1000
            && seconds.to == existing.interval_ms.to / 1000)
}

pub open spec fn measured_range_seconds(ranges: Seq<Range>) -> nat
    decreases ranges.len(),
{
    if ranges.len() == 0 {
        0
    } else {
        let range = ranges.first();
        let length = if range.to > range.from { (range.to - range.from) as nat } else { 0 };
        length + measured_range_seconds(ranges.drop_first())
    }
}

pub open spec fn measured_extent_millis_rule(existing: Seq<Range>, residual: Seq<Range>, result: Option<u64>) -> bool {
    let total = 1000 * (measured_range_seconds(existing) + measured_range_seconds(residual));
    result.is_some() == (total <= u64::MAX)
        && (result matches Some(milliseconds) ==> milliseconds == total)
}

pub open spec fn measured_extent_matches_rule(retained: &str, measured: &str, result: bool) -> bool {
    result == (retained@ == measured@)
}

pub open spec fn measured_record_ready_rule<T>(
    record: MeasuredRecordRead<T>, result: Result<T, Outcome<'static>>,
) -> bool {
    match result {
        Ok(value) => record == MeasuredRecordRead::AllocatedStatement(Some(value))
            || record == MeasuredRecordRead::FrozenFact(Some(value))
            || record == MeasuredRecordRead::ResidualResource(Some(value))
            || record == MeasuredRecordRead::RetainedManifest(Some(value)),
        Err(Outcome::Retry(reason)) => match record {
            MeasuredRecordRead::AllocatedStatement(None) => reason@ == "allocated_statement_pending"@,
            MeasuredRecordRead::FrozenFact(None) => reason@ == "measured_manifest_missing"@,
            MeasuredRecordRead::ResidualResource(None) => reason@ == "residual_resource_missing"@,
            MeasuredRecordRead::RetainedManifest(None) => reason@ == "retained_manifest_pending"@,
            _ => false,
        },
        _ => false,
    }
}

pub open spec fn measured_refresh_wait_rule<T>(
    retained: Option<T>, result: Option<Outcome<'static>>,
) -> bool {
    result.is_some() == retained.is_some()
        && (result matches Some(outcome) ==>
            (outcome matches Outcome::Retry(reason) && reason@ == "refresh_hold_pending"@))
}

pub open spec fn measured_rebuild_write_rule(outcome: Outcome<'_>, result: MeasuredRebuildWrite) -> bool {
    (result is Upsert) == (outcome is Retry)
        && (result matches MeasuredRebuildWrite::Upsert { delay_ms } ==> delay_ms == 60_000)
}

pub open spec fn measured_rebuild_coordinate_rule(
    source: Option<&str>, minute: Option<i64>, result: MeasuredRebuildCoordinate<'_>,
) -> bool {
    let available = source.is_some() && (minute matches Some(value) && value >= 0);
    let valid = available && measured_id_rule(source.unwrap().spec_bytes(), true)
        && minute.unwrap() % 60 == 0;
    &&& (result is Unavailable) == !available
    &&& (result is Corrupt) == (available && !valid)
    &&& (result matches MeasuredRebuildCoordinate::Ready { source: accepted, minute: accepted_minute }
        ==> valid && accepted@ == source.unwrap()@ && accepted_minute as int == minute.unwrap() as int)
}

pub open spec fn measured_rebuild_key_prefix(namespace_digest: &str, source: &str) -> Seq<char> {
    namespace_digest@ + seq!['/'] + source@ + seq!['/']
}

pub open spec fn measured_rebuild_digit(minute: u64, index: u32) -> char {
    let shift = ((15 - index) * 4) as u32;
    crate::measured_record_rules::measured_hex_nibble((((minute >> shift) & 15) as u8)) as char
}

pub open spec fn measured_rebuild_key_rule(
    namespace_digest: &str, source: &str, minute: u64, key: Seq<char>,
) -> bool {
    let prefix = measured_rebuild_key_prefix(namespace_digest, source);
    &&& key.len() == prefix.len() + 16
    &&& key.take(prefix.len() as int) == prefix
    &&& forall |i: int| prefix.len() <= i < key.len()
        ==> #[trigger] key[i] == measured_rebuild_digit(minute, (i - prefix.len()) as u32)
}

pub open spec fn measured_rebuild_stored_key_rule(
    fields: usize, stored: Option<&str>, expected: &str, result: bool,
) -> bool {
    result == (fields == 1 && (stored matches Some(value) && value@ == expected@))
}

pub open spec fn measured_rebuild_scan_rule(enabled: bool, result: Option<MeasuredRebuildScan>) -> bool {
    result.is_some() == enabled
        && (result matches Some(scan) ==> scan.lower_suffix@ == "/"@ && scan.upper_suffix@ == "0"@)
}

pub open spec fn measured_rebuild_finish_rule<E>(
    work: Result<(), E>, release: Result<(), E>, result: Result<(), E>,
) -> bool {
    (work matches Err(error) ==> result == Err(error))
        && ((work is Ok) ==> result == release)
}

pub open spec fn measured_rebuild_due_rule(now: i64, delay_ms: i64, result: (i64, bool)) -> bool {
    let due = now as int + delay_ms as int;
    result.1 == (due > i64::MAX)
        && result.0 as int == (if result.1 { due - 18_446_744_073_709_551_616 } else { due })
}

}
