use crate::measured_completeness_rules::measured_manifest_scope_rule;
use crate::usage_outbox_rules::decimal_prefix;

verus! {

pub open spec fn measured_refresh_stage_rule<Head, Previous, Frozen>(
    predecessor: Option<Head>,
    previous: Option<Previous>,
    complete: bool,
    frozen: Option<Frozen>,
    result: MeasuredRefreshStage<Previous, Frozen>,
) -> bool {
    &&& (result is Initial) == predecessor.is_none()
    &&& (result is Corrupt) == (
        predecessor.is_some() && (previous.is_none() || complete && frozen.is_none())
    )
    &&& (result is Unavailable) == (predecessor.is_some() && previous.is_some() && !complete)
    &&& (result is Compare) == (predecessor.is_some() && previous.is_some() && complete && frozen.is_some())
    &&& match result {
        MeasuredRefreshStage::Compare { previous: retained, frozen: current } =>
            previous == Some(retained) && frozen == Some(current),
        _ => true,
    }
}

pub open spec fn measured_replay_scope_rule(
    manifest: &MeasuredReplayManifest<'_>, target: &MeasuredReplayTarget<'_>, accepted: bool,
) -> bool {
    accepted == (
        measured_manifest_scope_rule(&manifest.scope, &target.scope, true)
            && manifest.fact_minute == target.scope.minute
            && manifest.issuer@ == target.issuer@
            && manifest.sandbox@ == target.sandbox@
    )
}

pub open spec fn measured_refresh_metric_rule(
    old_coverage: u128, new_coverage: u128, old_quantity: Option<&str>, new_quantity: Option<&str>,
    decision: MeasuredRefreshMetric,
) -> bool {
    &&& (decision is Retained) == (new_coverage >= old_coverage && old_quantity.is_none())
    &&& (decision is CheckSupport) == (
        new_coverage >= old_coverage && old_quantity.is_some() && new_quantity.is_some()
    )
    &&& (decision is RequireInvalidation) == (
        new_coverage < old_coverage || old_quantity.is_some() && new_quantity.is_none()
    )
}

pub open spec fn replay_binding_relevant_rule(
    binding: &MeasuredReplayBinding<'_>, sandbox: &str, owner: &str, metric: usize, relevant: bool,
) -> bool {
    relevant == (binding.verified && binding.home == (metric == 2)
        && binding.sandbox@ == sandbox@ && binding.owner@ == owner@)
}

pub open spec fn replay_binding_revokes_rule(
    previous: &MeasuredReplayBinding<'_>, current: &MeasuredReplayBinding<'_>, revokes: bool,
) -> bool {
    revokes == (!current.verified && previous.revision < current.revision
        && previous.id@ == current.id@ && previous.physical_key@ == current.physical_key@
        && previous.sandbox@ == current.sandbox@ && previous.owner@ == current.owner@)
}

pub open spec fn replay_has_revocation(
    binding: &MeasuredReplayBinding<'_>, current: Seq<MeasuredReplayBinding<'_>>, end: int,
) -> bool {
    exists |i: int| 0 <= i < end && replay_binding_revokes_rule(binding, #[trigger] &current[i], true)
}

pub open spec fn measured_bindings_invalidated_rule(
    previous: Seq<MeasuredReplayBinding<'_>>, current: Seq<MeasuredReplayBinding<'_>>,
    sandbox: &str, owner: &str, metric: usize, invalidated: bool,
) -> bool {
    let has_relevant = exists |i: int| 0 <= i < previous.len()
        && replay_binding_relevant_rule(#[trigger] &previous[i], sandbox, owner, metric, true);
    let missing_revocation = exists |i: int| 0 <= i < previous.len()
        && replay_binding_relevant_rule(#[trigger] &previous[i], sandbox, owner, metric, true)
        && !replay_has_revocation(&previous[i], current, current.len() as int);
    invalidated == (has_relevant && !missing_revocation)
}

pub open spec fn replay_ranges_ordered(ranges: Seq<Range>) -> bool {
    forall |i: int, j: int| #![trigger ranges[i], ranges[j]]
        0 <= i < j < ranges.len() ==> ranges[i].from <= ranges[j].from
}

pub open spec fn replay_range_contains(range: Range, point: int) -> bool {
    range.from <= point < range.to
}

pub open spec fn replay_ranges_contain(ranges: Seq<Range>, end: int, point: int) -> bool {
    exists |i: int| 0 <= i < end && replay_range_contains(#[trigger] ranges[i], point)
}

pub open spec fn replay_covered_prefix(ranges: Seq<Range>, end: int, start: u64, through: u64) -> bool {
    forall |point: int| start <= point < through ==> #[trigger] replay_ranges_contain(ranges, end, point)
}

pub open spec fn replay_covers_rule(target: Range, replacement: Seq<Range>, covered: bool) -> bool {
    covered == (forall |point: int| target.from <= point < target.to
        ==> #[trigger] replay_ranges_contain(replacement, replacement.len() as int, point))
}

pub open spec fn replay_same_assignment_rule(
    previous: &MeasuredReplayAssignment<'_>, current: &MeasuredReplayAssignment<'_>, matches: bool,
) -> bool {
    use crate::measured_completeness_rules::optional_measured_text_rule;

    let same_resource = previous.binding.home == current.binding.home && previous.binding.physical_key@ == current.binding.physical_key@
        && previous.volume_name@ == current.volume_name@ && previous.volume_uid@ == current.volume_uid@;
    let same_subject = previous.binding.sandbox@ == current.binding.sandbox@ && previous.binding.owner@ == current.binding.owner@;
    let same_incarnation = previous.deployment@ == current.deployment@
        && previous.native_sandbox_uid@ == current.native_sandbox_uid@
        && previous.claim_uid@ == current.claim_uid@
        && optional_measured_text_rule(previous.pod_name, current.pod_name, true)
        && optional_measured_text_rule(previous.pod_uid, current.pod_uid, true)
        && optional_measured_text_rule(previous.runtime_container_id, current.runtime_container_id, true)
        && previous.restart_count == current.restart_count
        && previous.runtime_generation == current.runtime_generation;
    matches == (previous.binding.revision <= current.binding.revision && same_resource && same_subject && same_incarnation)
}

pub open spec fn replay_sample_key_rule(bits: u64, key: u64) -> bool {
    let centre: int = 9_223_372_036_854_775_808;
    let magnitude = (bits as int) % centre;
    let position = if bits as int >= centre { -magnitude } else { magnitude };
    key as int == centre + position
}

pub open spec fn replay_first_segment_rule<Segment>(
    segments: Seq<MeasuredReplaySegment<'_, Segment>>,
    binding: &str,
    found: Option<&Segment>,
) -> bool {
    match found {
        None => forall |i: int| 0 <= i < segments.len() ==> (#[trigger] segments[i]).id@ != binding@,
        Some(found) => exists |index: int| 0 <= index < segments.len()
            && (#[trigger] segments[index]).id@ == binding@ && found == &segments[index].value
            && forall |i: int| 0 <= i < index ==> (#[trigger] segments[i]).id@ != binding@,
    }
}

pub open spec fn replay_support_successor_rule(
    previous_id: &str, previous: &MeasuredReplayAssignment<'_>,
    current_id: &str, current: &MeasuredReplayAssignment<'_>,
    witness: MeasuredReplayWitness<'_>, accepted: bool,
) -> bool {
    let witness_owned_by_current = match witness {
        MeasuredReplayWitness::Physical => current.binding.verified,
        MeasuredReplayWitness::Observation(binding_id) => current.binding.id@ == binding_id@,
    };
    accepted == (previous_id@ == current_id@ && witness_owned_by_current
        && replay_same_assignment_rule(previous, current, true))
}

pub open spec fn measured_replay_decimal_start(bytes: Seq<u8>) -> int {
    if bytes.len() > 0 && bytes[0] == b'+' { 1 } else { 0 }
}

pub open spec fn measured_replay_decimal_rule(bytes: Seq<u8>, amount: Option<u128>) -> bool {
    let start = measured_replay_decimal_start(bytes);
    let end = bytes.len() as int;
    let entire_decimal = start < end
        && (forall |j: int| start <= j < end ==> b'0' <= #[trigger] bytes[j] <= b'9')
        && (forall |j: int| start <= j <= end
            ==> #[trigger] decimal_prefix(bytes.subrange(start, j)) <= u128::MAX);
    match amount {
        Some(amount) => entire_decimal && amount as int == decimal_prefix(bytes.subrange(start, end)),
        None => !entire_decimal,
    }
}

pub open spec fn replay_physical_ordered(rows: Seq<MeasuredPhysicalSupport<'_>>) -> bool {
    forall |i: int, j: int| #![trigger rows[i], rows[j]]
        0 <= i < j < rows.len() ==> rows[i].range.from <= rows[j].range.from
}

pub open spec fn replay_physical_point(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>, point: int,
) -> bool {
    exists |i: int| 0 <= i < current.len()
        && replay_range_contains((#[trigger] current[i]).range, point)
        && replay_support_successor_rule(retained.original_id, &retained.assignment,
                current[i].original_id, &current[i].assignment, MeasuredReplayWitness::Physical, true)
}

pub open spec fn replay_physical_ranges_rule(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>, ranges: Seq<Range>,
) -> bool {
    &&& replay_ranges_ordered(ranges)
    &&& forall |point: int| #[trigger] replay_physical_point(retained, current, point)
        == #[trigger] replay_ranges_contain(ranges, ranges.len() as int, point)
}

pub open spec fn replay_physical_row_covered(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>,
) -> bool {
    forall |point: int| retained.range.from <= point < retained.range.to
        ==> #[trigger] replay_physical_point(retained, current, point)
}

pub open spec fn replay_retains_physical_rule(
    previous: Seq<MeasuredPhysicalSupport<'_>>, current: Seq<MeasuredPhysicalSupport<'_>>,
    sandbox: &str, owner: &str, metric: usize, retained: bool,
) -> bool {
    retained == (forall |i: int| 0 <= i < previous.len()
        && replay_binding_relevant_rule(&(#[trigger] previous[i]).assignment.binding, sandbox, owner, metric, true)
        ==> replay_physical_row_covered(&previous[i], current))
}

pub open spec fn replay_has_sample_successor(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>,
    sample_id: &str,
) -> bool {
    exists |i: int| 0 <= i < current.len()
        && replay_support_successor_rule(retained.original_id, &retained.assignment,
            (#[trigger] current[i]).original_id, &current[i].assignment,
            MeasuredReplayWitness::Observation(sample_id), true)
}

pub open spec fn replay_sample_ordered(observations: Seq<MeasuredSampleSpan<'_>>) -> bool {
    forall |i: int, j: int| #![trigger observations[i], observations[j]]
        0 <= i < j < observations.len() ==> observations[i].range.from <= observations[j].range.from
}

pub open spec fn replay_sample_point(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>,
    observations: Seq<MeasuredSampleSpan<'_>>, metric: usize, point: int,
) -> bool {
    exists |i: int| 0 <= i < observations.len() && (#[trigger] observations[i]).metric == metric
        && replay_range_contains(observations[i].range, point)
        && replay_has_sample_successor(retained, current, observations[i].binding_id)
}

pub open spec fn replay_sample_ranges_rule(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>,
    observations: Seq<MeasuredSampleSpan<'_>>, metric: usize, ranges: Seq<Range>,
) -> bool {
    &&& replay_ranges_ordered(ranges)
    &&& forall |point: int| #[trigger] replay_sample_point(retained, current, observations, metric, point)
        == #[trigger] replay_ranges_contain(ranges, ranges.len() as int, point)
}

pub open spec fn replay_sample_span_covered(
    retained: &MeasuredPhysicalSupport<'_>, span: Range, current: Seq<MeasuredPhysicalSupport<'_>>,
    observations: Seq<MeasuredSampleSpan<'_>>, metric: usize,
) -> bool {
    forall |point: int| span.from <= point < span.to
        ==> #[trigger] replay_sample_point(retained, current, observations, metric, point)
}

pub open spec fn replay_sample_row_covered(
    retained: &MeasuredPhysicalSupport<'_>, old: &MeasuredRetainedSample<'_>,
    current: Seq<MeasuredPhysicalSupport<'_>>, observations: Seq<MeasuredSampleSpan<'_>>,
) -> bool {
    forall |i: int| 0 <= i < old.spans.len()
        ==> replay_sample_span_covered(retained, #[trigger] old.spans@[i], current, observations, old.metric)
}

pub open spec fn replay_sample_preserved(
    previous: Seq<MeasuredReplaySegment<'_, MeasuredPhysicalSupport<'_>>>,
    sample: &MeasuredRetainedSample<'_>, current: Seq<MeasuredPhysicalSupport<'_>>,
    observations: Seq<MeasuredSampleSpan<'_>>,
) -> bool {
    exists |retained: &MeasuredPhysicalSupport<'_>|
        #[trigger] replay_first_segment_rule(previous, sample.binding_id, Some(retained))
        && replay_sample_row_covered(retained, sample, current, observations)
}

pub open spec fn replay_retains_samples_rule(
    previous: Seq<MeasuredReplaySegment<'_, MeasuredPhysicalSupport<'_>>>,
    old: Seq<MeasuredRetainedSample<'_>>, current: Seq<MeasuredPhysicalSupport<'_>>,
    observations: Seq<MeasuredSampleSpan<'_>>, metric: usize, retained: bool,
) -> bool {
    retained == (forall |i: int| 0 <= i < old.len() && (#[trigger] old[i]).metric == metric
        ==> replay_sample_preserved(previous, &old[i], current, observations))
}

pub open spec fn replay_sample_successor_rule(
    retained: &MeasuredPhysicalSupport<'_>, current: Seq<MeasuredPhysicalSupport<'_>>,
    sample_id: &str, accepted: bool,
) -> bool {
    accepted == replay_has_sample_successor(retained, current, sample_id)
}

pub open spec fn replay_observation_covered_rule(
    retained: &MeasuredPhysicalSupport<'_>, old: &MeasuredRetainedSample<'_>,
    current: Seq<MeasuredPhysicalSupport<'_>>, observations: Seq<MeasuredSampleSpan<'_>>, covered: bool,
) -> bool {
    covered == replay_sample_row_covered(retained, old, current, observations)
}

pub open spec fn measured_replay_probe_rule(
    previous: &MeasuredReplayMetricInput<'_>, current: &MeasuredReplayMetricInput<'_>,
    outcome: Option<MeasuredRefreshMetric>,
) -> bool {
    match outcome {
        None => measured_replay_decimal_rule(previous.coverage@, None)
            || measured_replay_decimal_rule(current.coverage@, None),
        Some(outcome) => exists |old: u128, new: u128|
            #[trigger] measured_replay_decimal_rule(previous.coverage@, Some(old))
            && #[trigger] measured_replay_decimal_rule(current.coverage@, Some(new))
            && measured_refresh_metric_rule(old, new, previous.quantity, current.quantity, outcome),
    }
}

#[verifier::prophetic]
pub open spec fn measured_replay_metric_passes<Support: Fn(usize) -> bool, Revokes: Fn(usize) -> bool>(
    previous: &MeasuredReplayMetricInput<'_>, current: &MeasuredReplayMetricInput<'_>,
    metric: usize, support: Support, revokes: Revokes,
) -> bool {
    exists |probe: MeasuredRefreshMetric| #[trigger] measured_replay_probe_rule(previous, current, Some(probe))
        && (probe is Retained
            || probe is CheckSupport && support.ensures((metric,), true)
            || (probe is RequireInvalidation || probe is CheckSupport && support.ensures((metric,), false))
                && revokes.ensures((metric,), true))
}

#[verifier::prophetic]
pub open spec fn measured_replay_metrics_rule<Support: Fn(usize) -> bool, Revokes: Fn(usize) -> bool>(
    previous: Seq<MeasuredReplayMetricInput<'_>>, current: Seq<MeasuredReplayMetricInput<'_>>,
    support: Support, revokes: Revokes, result: Result<(), MeasuredReplayMetricFailure>,
) -> bool {
    let inspected = match result {
        Ok(()) => 3,
        Err(MeasuredReplayMetricFailure::Corrupt(metric)) |
            Err(MeasuredReplayMetricFailure::EvidenceLoss(metric)) => metric,
    };
    &&& (inspected > 0 ==> measured_replay_metric_passes(&previous[0], &current[0], 0, support, revokes))
    &&& (inspected > 1 ==> measured_replay_metric_passes(&previous[1], &current[1], 1, support, revokes))
    &&& (inspected > 2 ==> measured_replay_metric_passes(&previous[2], &current[2], 2, support, revokes))
    &&& match result {
        Ok(()) => true,
        Err(MeasuredReplayMetricFailure::Corrupt(metric)) => metric < 3
            && measured_replay_probe_rule(&previous[metric as int], &current[metric as int], None),
        Err(MeasuredReplayMetricFailure::EvidenceLoss(metric)) => metric < 3
            && exists |probe: MeasuredRefreshMetric|
                #[trigger] measured_replay_probe_rule(&previous[metric as int], &current[metric as int], Some(probe))
                && (probe is RequireInvalidation || probe is CheckSupport && support.ensures((metric,), false))
                && revokes.ensures((metric,), false),
    }
}

}
