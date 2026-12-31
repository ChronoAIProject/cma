use crate::measured_completeness_rules::optional_measured_text_rule;

verus! {
pub open spec fn measured_prepare_elapsed(now: u64, lookback: u64) -> int {
    if now < lookback { 0 } else { now as int - lookback as int }
}

pub open spec fn measured_prepare_boundary_rule(now: u64, lookback: u64, boundary: u64) -> bool {
    let elapsed = measured_prepare_elapsed(now, lookback);
    boundary as int % 60 == 0 && boundary as int <= elapsed < boundary as int + 60
}

pub open spec fn measured_prepare_minute_rule(
    now: u64, capture_start: u64, next_minute: u64, replay_minute: u64, replay_turn: bool,
    selected: Option<MeasuredPrepareMinute>,
) -> bool {
    let closed_before = measured_prepare_elapsed(now, 120) / 60 * 60;
    let age_floor = measured_prepare_elapsed(now, 2_592_000) / 60 * 60;
    let replay_floor = if age_floor >= capture_start { age_floor } else { capture_start as int };
    let replay_at = if replay_floor >= replay_minute { replay_floor } else { replay_minute as int };
    let replay_available = replay_at < next_minute && (replay_turn || next_minute >= closed_before);
    let wanted = if replay_available { replay_at } else { next_minute as int };
    match selected {
        None => wanted >= closed_before,
        Some(read) => read.minute as int == wanted && wanted < closed_before && read.replay == replay_available,
    }
}

pub open spec fn measured_prepare_binding_header_rule(
    stored: &MeasuredStoredBinding<'_>,
    decoded: &MeasuredDecodedBinding<'_>,
    accepted: bool,
) -> bool {
    accepted == (
        optional_measured_text_rule(stored.id, Some(decoded.id), true)
        && decoded.revision <= i64::MAX as u64
        && stored.revision == Some(decoded.revision as i64)
        && optional_measured_text_rule(stored.physical_key, Some(decoded.physical_key), true)
    )
}

pub open spec fn measured_prepare_runtime_merge_rule(
    existing: (Option<&str>, Option<u64>), incoming: (Option<&str>, Option<u64>),
    plan: MeasuredResourceMerge,
) -> bool {
    let same_id = optional_measured_text_rule(existing.0, incoming.0, true);
    let conflict = existing.0.is_some() && !(same_id && existing.1 == incoming.1);
    let expected = if conflict {
        Some("mixed_runtime_incarnations")
    } else if incoming.0.is_none() || incoming.1.is_none() {
        Some("logical_runtime_missing")
    } else {
        None
    };
    plan.use_incoming == !conflict && optional_measured_text_rule(plan.hold, expected, true)
}

pub open spec fn measured_prepare_home_merge_rule(
    existing: (Option<&str>, Option<&str>), incoming: (Option<&str>, Option<&str>),
    plan: MeasuredResourceMerge,
) -> bool {
    let same_id = optional_measured_text_rule(existing.0, incoming.0, true);
    let same_generation = optional_measured_text_rule(existing.1, incoming.1, true);
    let conflict = existing.0.is_some() && !(same_id && same_generation);
    let expected = if conflict {
        Some("mixed_home_incarnations")
    } else if incoming.0.is_none() || incoming.1.is_none() {
        Some("logical_home_missing")
    } else {
        None
    };
    plan.use_incoming == !conflict && optional_measured_text_rule(plan.hold, expected, true)
}

pub open spec fn measured_capture_subject_matches(
    subject: &MeasuredCaptureSubject<'_>, actual: &MeasuredCaptureSubject<'_>,
) -> bool {
    subject.stream@ == actual.stream@ && subject.owner@ == actual.owner@ && subject.sandbox@ == actual.sandbox@
}

pub open spec fn measured_capture_time(window: Range, actual: Range) -> Range {
    Range {
        from: if window.from >= actual.from { window.from } else { actual.from },
        to: if window.to <= actual.to { window.to } else { actual.to },
    }
}

pub open spec fn measured_capture_resources_rule(
    capture: &MeasuredLifecycleCapture<'_>, current: MeasuredPrepareResource<'_>,
    next: MeasuredPrepareResource<'_>, runtime: MeasuredResourceMerge, home: MeasuredResourceMerge,
) -> bool {
    &&& if capture.running {
        measured_prepare_runtime_merge_rule(
            (current.runtime_id, current.runtime_generation),
            (capture.resource.runtime_id, capture.resource.runtime_generation),
            runtime,
        )
    } else { !runtime.use_incoming && runtime.hold.is_none() }
    &&& if capture.disk_gib > 0 {
        measured_prepare_home_merge_rule(
            (current.home_id, current.home_generation),
            (capture.resource.home_id, capture.resource.home_generation),
            home,
        )
    } else { !home.use_incoming && home.hold.is_none() }
    &&& if runtime.use_incoming {
        next.runtime_id == capture.resource.runtime_id
            && next.runtime_generation == capture.resource.runtime_generation
    } else {
        next.runtime_id == current.runtime_id && next.runtime_generation == current.runtime_generation
    }
    &&& if home.use_incoming {
        next.home_id == capture.resource.home_id && next.home_generation == capture.resource.home_generation
    } else {
        next.home_id == current.home_id && next.home_generation == current.home_generation
    }
}

pub open spec fn measured_capture_step_hold(
    capture: &MeasuredLifecycleCapture<'_>, time: Range, previous: MeasuredLifecycleState<'_>,
    runtime: MeasuredResourceMerge, home: MeasuredResourceMerge,
) -> Option<&'static str> {
    if home.hold.is_some() {
        home.hold
    } else if runtime.hold.is_some() {
        runtime.hold
    } else if capture.source_gap || previous.covered_until != time.from {
        Some("lifecycle_gap")
    } else {
        previous.hold
    }
}

pub open spec fn measured_prepare_lifecycle_step_rule(
    subject: &MeasuredCaptureSubject<'_>, window: Range, previous: MeasuredLifecycleState<'_>,
    capture: &MeasuredLifecycleCapture<'_>, step: Option<MeasuredLifecycleStep<'_>>,
) -> bool {
    let valid = measured_capture_subject_matches(subject, &capture.subject);
    let time = measured_capture_time(window, capture.time);
    match step {
        None => !valid,
        Some(step) => {
            &&& valid
            &&& step.compute == (if capture.running { Some(time) } else { None })
            &&& step.home == (if capture.disk_gib > 0 { Some(time) } else { None })
            &&& step.state.covered_until == time.to
            &&& exists |runtime: MeasuredResourceMerge, home: MeasuredResourceMerge|
                measured_capture_resources_rule(capture, previous.resource, step.state.resource, runtime, home)
                && step.state.hold == measured_capture_step_hold(capture, time, previous, runtime, home)
        },
    }
}

pub open spec fn measured_lifecycle_state_before<'a>(
    window: Range, trace: Seq<MeasuredLifecycleStep<'a>>, position: int,
) -> MeasuredLifecycleState<'a> {
    if position == 0 {
        MeasuredLifecycleState {
            resource: MeasuredPrepareResource {
                runtime_id: None, runtime_generation: None, home_id: None, home_generation: None,
            },
            covered_until: window.from, hold: None,
        }
    } else {
        trace[position - 1].state
    }
}

pub open spec fn measured_lifecycle_trace(
    subject: &MeasuredCaptureSubject<'_>, window: Range,
    captures: Seq<MeasuredLifecycleCapture<'_>>, trace: Seq<MeasuredLifecycleStep<'_>>,
) -> bool {
    trace.len() <= captures.len()
        && (forall |i: int| 0 <= i < trace.len() ==>
            #[trigger] measured_prepare_lifecycle_step_rule(subject, window,
                measured_lifecycle_state_before(window, trace, i), &captures[i], Some(trace[i])))
}

pub open spec fn measured_lifecycle_compute(trace: Seq<MeasuredLifecycleStep<'_>>) -> Seq<Range>
    decreases trace.len(),
{
    if trace.len() == 0 {
        Seq::empty()
    } else {
        match trace.last().compute {
            Some(range) => measured_lifecycle_compute(trace.drop_last()).push(range),
            None => measured_lifecycle_compute(trace.drop_last()),
        }
    }
}

pub open spec fn measured_lifecycle_home(trace: Seq<MeasuredLifecycleStep<'_>>) -> Seq<Range>
    decreases trace.len(),
{
    if trace.len() == 0 {
        Seq::empty()
    } else {
        match trace.last().home {
            Some(range) => measured_lifecycle_home(trace.drop_last()).push(range),
            None => measured_lifecycle_home(trace.drop_last()),
        }
    }
}

pub open spec fn measured_prepare_lifecycle_rule(
    subject: &MeasuredCaptureSubject<'_>, window: Range, captures: Seq<MeasuredLifecycleCapture<'_>>,
    prepared: Option<MeasuredPreparedLifecycle<'_>>,
) -> bool {
    match prepared {
        None => exists |i: int| 0 <= i < captures.len()
            && !measured_capture_subject_matches(subject, &(#[trigger] captures[i]).subject),
        Some(prepared) => exists |trace: Seq<MeasuredLifecycleStep<'_>>|
            trace.len() == captures.len()
            && #[trigger] measured_lifecycle_trace(subject, window, captures, trace)
            && prepared.resource == measured_lifecycle_state_before(window, trace, trace.len() as int).resource
            && prepared.compute@ == measured_lifecycle_compute(trace)
            && prepared.home@ == measured_lifecycle_home(trace)
            && (prepared.hold == if measured_lifecycle_state_before(window, trace, trace.len() as int).covered_until == window.to {
                measured_lifecycle_state_before(window, trace, trace.len() as int).hold
            } else {
                Some("lifecycle_incomplete")
            }),
    }
}

pub open spec fn measured_prepare_source_rule(
    expected: &MeasuredPrepareSource<'_>, actual: &MeasuredPrepareSource<'_>, accepted: bool,
) -> bool {
    accepted == (expected.epoch@ == actual.epoch@ && expected.owner@ == actual.owner@
        && expected.namespace@ == actual.namespace@)
}

pub open spec fn measured_prepare_revision_rule(revision: i64, selected: Option<i64>) -> bool {
    selected.is_some() == (revision >= 0)
        && (selected matches Some(value) ==> value == revision)
}

pub open spec fn measured_prepare_inventory_rule(count: usize, reserve_next: bool, accepted: bool) -> bool {
    accepted == (count as int + if reserve_next { 1int } else { 0int } <= 64)
}

pub open spec fn measured_bridge_resource_match_rule(
    existing: MeasuredPrepareResource<'_>, incoming: MeasuredPrepareResource<'_>, home: bool, matches: bool,
) -> bool {
    matches == if home {
        optional_measured_text_rule(existing.home_id, incoming.home_id, true)
            && optional_measured_text_rule(existing.home_generation, incoming.home_generation, true)
    } else {
        optional_measured_text_rule(existing.runtime_id, incoming.runtime_id, true)
            && existing.runtime_generation == incoming.runtime_generation
    }
}

pub open spec fn measured_prepare_retained_resource_rule(
    captures: Seq<MeasuredPrepareResource<'_>>, incoming: MeasuredPrepareResource<'_>, home: bool, matches: bool,
) -> bool {
    matches == (exists |i: int| 0 <= i < captures.len()
        && measured_bridge_resource_match_rule(#[trigger] captures[i], incoming, home, true))
}

pub open spec fn measured_prepare_bridge_rule(
    binding: &MeasuredPrepareBridgeBinding<'_>, bridge: &MeasuredPrepareBridgeBinding<'_>,
    current: MeasuredPrepareResource<'_>, incoming: MeasuredPrepareResource<'_>,
    captures: Seq<MeasuredPrepareResource<'_>>, home: bool, plan: MeasuredPrepareBridgePlan,
) -> bool {
    let live = measured_bridge_resource_match_rule(current, incoming, home, true);
    let retained = measured_prepare_retained_resource_rule(captures, incoming, home, true);
    let identity = binding.id@ == bridge.id@ && binding.physical_key@ == bridge.physical_key@
        && binding.sandbox@ == bridge.sandbox@ && binding.owner@ == bridge.owner@;
    plan.merge_resource == (retained && !live) && plan.retain_proof == (identity && (live || retained))
}

pub open spec fn measured_prepare_endpoint_rule(minute: u64, after: u64, end: u64) -> bool {
    end as int == minute as int + after as int
}

pub open spec fn measured_prepare_query_range_rule(minute: u64, window: Range) -> bool {
    window.to as int == minute as int + 180
        && window.from as int == if minute < 120 { 0 } else { minute as int - 120 }
}

pub open spec fn measured_prepare_local_binding_rule(
    subject: &str, owner: &str, candidate_subject: &str, candidate_owner: &str, local: bool,
) -> bool {
    local == (subject@ == candidate_subject@ && owner@ == candidate_owner@)
}

pub open spec fn measured_prepare_next_segment_rule(
    id: &str, candidates: Seq<&str>, start: usize, selected: Option<usize>,
) -> bool {
    match selected {
        None => forall |i: int| start <= i < candidates.len() ==> (#[trigger] candidates[i])@ != id@,
        Some(index) => start <= index < candidates.len() && candidates[index as int]@ == id@
            && forall |i: int| start <= i < index ==> (#[trigger] candidates[i])@ != id@,
    }
}

pub open spec fn measured_prepare_segment_rule(
    from: u64, until: Option<u64>, observed: u64, proof_from: u64, proof_until: u64, segment: Range,
) -> bool {
    let end = match until { Some(value) => value, None => observed };
    segment.from >= from && segment.from >= proof_from
        && (segment.from == from || segment.from == proof_from)
        && (if end <= segment.from || proof_until <= segment.from {
            segment.to == segment.from
        } else {
            segment.to <= end && segment.to <= proof_until
                && (segment.to == end || segment.to == proof_until)
        })
}

pub open spec fn measured_prepare_segment_indices_rule(
    id: &str, candidates: Seq<&str>, through: int, selected: Seq<usize>,
) -> bool {
    &&& forall |i: int| 0 <= i < selected.len() ==> (#[trigger] selected[i]) < through
    &&& forall |i: usize| (i as int) < through
        ==> (#[trigger] selected.contains(i)) == (candidates[i as int]@ == id@)
    &&& forall |i: int, j: int| #![trigger selected[i], selected[j]]
        0 <= i < j < selected.len() ==> selected[i] < selected[j]
}

}
