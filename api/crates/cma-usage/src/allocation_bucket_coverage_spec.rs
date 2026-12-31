verus! {
use vstd::math::min;
pub open spec fn bucket_start_rule(day: u64, requested_start: u64, result: Result<()>) -> bool {
    if day <= requested_start { result == Ok(()) } else { result == Err(MetricsError::Unavailable) }
}

pub open spec fn bucket_range_rule(day: Range, requested: Range, result: Result<()>) -> bool {
    if day.from <= requested.from < requested.to <= day.to {
        result == Ok(())
    } else {
        result == Err(MetricsError::Unavailable)
    }
}

pub open spec fn bucket_prepared_rule(
    day_end: u64, stored: u64, live_revision: u64, observed: u64,
    boundary: Option<BoundarySource>, result: bool,
) -> bool {
    result <==> (boundary matches Some(source) && source.queried_to == day_end
        && (stored == live_revision || day_end <= observed))
}

pub open spec fn projection_prefix_rule(
    has_continuity: bool, boundary: Option<BoundarySource>, requested_end: u64,
    observed: u64, stored: u64, live_revision: u64, result: bool,
) -> bool {
    result <==> has_continuity
        && (boundary matches Some(prefix)
            && prefix.scope_valid
            && min(requested_end as int, observed as int) <= prefix.queried_to
            && (stored != live_revision ==> requested_end <= observed))
}

pub open spec fn delta_prefix_rule(
    lifecycle: (bool, bool), has_continuity: bool, boundary: Option<BoundarySource>,
    day_end: u64, observed: u64, stored: u64, live_revision: u64, result: Option<u64>,
) -> bool {
    &&& result.is_some() <==> lifecycle.0 == lifecycle.1 && has_continuity && stored < live_revision
        && (boundary matches Some(prefix)
            && prefix.scope_valid
            && min(observed as int, day_end as int) <= prefix.queried_to)
    &&& result matches Some(revision) ==> revision == stored
}

pub open spec fn baseline_change_rule(
    stored: (u64, bool), live: (u64, bool), result: Result<bool>,
) -> bool {
    &&& (result == Ok(true)) <==> stored.1 == live.1
    &&& (result == Ok(false)) <==> stored.1 && !live.1 && stored.0 < live.0
    &&& (result == Err(MetricsError::Unavailable)) <==>
        stored.1 != live.1 && (!stored.1 || live.1 || stored.0 >= live.0)
    &&& result.is_ok() || result == Err(MetricsError::Unavailable)
}

pub open spec fn allocation_equality_rule(left: &Allocation, right: &Allocation, same: bool) -> bool {
    same <==> left.running == right.running
        && (left.cpu_millis, left.memory_mib, left.disk_gib)
            == (right.cpu_millis, right.memory_mib, right.disk_gib)
}

pub open spec fn original_identity(stored: &AllocationSource<'_>, live: &SandboxUsage) -> bool {
    (stored.sandbox@, stored.owner@, stored.created, stored.tracking)
        == (live.sandbox_id.0@, live.owner.0@, live.created_at, live.tracking_started_at)
}

pub open spec fn recorded_coordinates(stored: &AllocationSource<'_>, live: &SandboxUsage) -> bool {
    (stored.sequence, stored.source_revision, stored.observed)
        == (live.source_seq, live.source_revision, live.last_observed_at)
}

pub open spec fn source_advanced_monotonically(stored: &AllocationSource<'_>, live: &SandboxUsage) -> bool {
    stored.sequence <= live.source_seq
        && stored.source_revision <= live.source_revision
        && stored.observed <= live.last_observed_at
}

pub open spec fn valid_baseline(stored: &AllocationSource<'_>, live: &SandboxUsage) -> bool {
    stored.complete_lifecycle == live.complete_lifecycle
        || (stored.complete_lifecycle && !live.complete_lifecycle && stored.revision < live.revision)
}

pub open spec fn retained_source_rule(
    bucket: &RetainedCoverage<'_>, live: &SandboxUsage,
    result: Result<Option<bool>>,
) -> bool {
    let stored = &bucket.source;
    let same_revision = stored.revision == live.revision;
    let advanced = stored.revision < live.revision;
    let valid = original_identity(stored, live) && valid_baseline(stored, live)
        && (same_revision ==> recorded_coordinates(stored, live)
            && allocation_equality_rule(stored.allocation, &live.allocation, true))
        && (advanced ==> source_advanced_monotonically(stored, live));
    if !valid {
        result == Err(MetricsError::Unavailable)
    } else if same_revision {
        result == Ok(Some(bucket.projected_tail == 0
            || crate::sandbox_usage::current_allocation_rule(live, &live.allocation)))
    } else if stored.complete_lifecycle != live.complete_lifecycle {
        result == Ok(Some(false))
    } else {
        result == Ok(None)
    }
}

pub open spec fn historical_coverage_rule(
    bucket: &RetainedCoverage<'_>, live: &SandboxUsage,
    day: Range, cutoff: u64, boundary_cutoff: Option<u64>, complete: bool, result: bool,
) -> bool {
    let stored = &bucket.source;
    let observed_day = day.to <= stored.observed
        && (cutoff == day.to || boundary_cutoff == Some(day.to));
    result <==> (complete || observed_day)
        && (day.from < stored.observed || day.from <= live.created_at)
        && stored.revision < live.revision
        && stored.observed <= live.last_observed_at
        && bucket.projected_tail == 0
}

pub open spec fn event_has_scope(state: &SandboxUsage, event: &UsageEvent) -> bool {
    event.sandbox_id.0@ == state.sandbox_id.0@ && event.owner.0@ == state.owner.0@
}

pub open spec fn retained_event_scope_rule(state: &SandboxUsage, events: Seq<UsageEvent>, result: bool) -> bool {
    result <==> forall |i: int| 0 <= i < events.len() ==> #[trigger] event_has_scope(state, &events[i])
}

pub open spec fn boundary_event_rule(day: u64, end: u64, result: bool) -> bool {
    result <==> day < end
}

pub open spec fn compact_event(event: UsageEvent) -> BoundaryEvent {
    BoundaryEvent {
        revision: event.revision,
        kind: event.kind,
        started_at: event.started_at,
        ended_at: event.ended_at,
        allocation: event.allocation,
    }
}

pub open spec fn compact_prefix(events: Seq<UsageEvent>, day: u64) -> Seq<BoundaryEvent> {
    events.filter(|event: UsageEvent| event.ended_at > day)
        .map_values(|event: UsageEvent| compact_event(event))
}

pub open spec fn boundary_capture_rule(
    state: &SandboxUsage, events: Seq<UsageEvent>, day: u64, queried_to: u64,
    result: &BoundaryCapture,
) -> bool {
    &&& result.source.queried_to == queried_to
    &&& retained_event_scope_rule(state, events, result.source.scope_valid)
    &&& result.events@ =~= if result.source.scope_valid {
        compact_prefix(events, day)
    } else {
        Seq::<BoundaryEvent>::empty()
    }
}

pub open spec fn expanded_event(state: &SandboxUsage, input: &BoundaryEvent, event: &UsageEvent) -> bool {
    &&& event.sandbox_id == state.sandbox_id && event.owner == state.owner
    &&& event.kind == input.kind
    &&& event.started_at == input.started_at && event.ended_at == input.ended_at
    &&& event.allocation == input.allocation && event.next_allocation == input.allocation
    &&& event.source_seq == 0 && event.status@.len() == 0
    &&& event.quantity == (UsageTotals {
        uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0,
    })
}

pub open spec fn boundary_expansion_rule(
    state: &SandboxUsage, events: Seq<BoundaryEvent>, result: Seq<UsageEvent>,
) -> bool {
    &&& events.len() == result.len()
    &&& forall |i: int| 0 <= i < result.len() ==>
        expanded_event(state, &events[i], #[trigger] &result[i])
        && result[i].revision == events[i].revision
}

pub open spec fn valid_event(event: BoundaryEvent, bounds: PrefixBounds, source: BoundarySource) -> bool {
    &&& event.revision <= bounds.revision
    &&& event.started_at <= event.ended_at <= bounds.observed
    &&& bounds.day.from < event.ended_at
    &&& event.started_at < source.queried_to
}

pub open spec fn valid_retained_prefix(
    events: Seq<BoundaryEvent>, bounds: PrefixBounds, source: BoundarySource,
) -> bool {
    forall |i: int| 0 <= i < events.len() ==> valid_event(#[trigger] events[i], bounds, source)
        && (i > 0 ==> events[i - 1].revision < events[i].revision)
}

pub open spec fn validate_prefix_rule(
    bounds: PrefixBounds, source: BoundarySource, events: Seq<BoundaryEvent>, result: Result<()>,
) -> bool {
    let admissible = events.len() <= 100_000
        && bounds.cutoff <= source.queried_to <= bounds.day.to
        && (events.len() > 0 ==> source.scope_valid)
        && valid_retained_prefix(events, bounds, source);
    if admissible { result == Ok(()) } else { result == Err(MetricsError::Unavailable) }
}

pub open spec fn valid_append(event: &UsageEvent, state: &SandboxUsage, prior_revision: u64) -> bool {
    &&& event.sandbox_id.0@ == state.sandbox_id.0@
    &&& prior_revision < event.revision <= state.revision
    &&& event.started_at <= event.ended_at <= state.last_observed_at
}

pub open spec fn valid_appended(events: Seq<UsageEvent>, state: &SandboxUsage, prior_revision: u64) -> bool {
    forall |i: int| 0 <= i < events.len() ==> valid_append(#[trigger] &events[i], state, prior_revision)
        && (i > 0 ==> events[i - 1].revision < events[i].revision)
}

pub open spec fn appended_input_rule(state: &SandboxUsage, prior_revision: u64, events: Seq<UsageEvent>, result: bool) -> bool {
    result <==> valid_appended(events, state, prior_revision)
}

pub open spec fn append_overlap_rule(
    observed: u64, events: Seq<UsageEvent>, result: bool,
) -> bool {
    result <==> exists |i: int| 0 <= i < events.len() && #[trigger] events[i].started_at < observed
}

pub open spec fn appended_replay_rule(
    state: &SandboxUsage, prior_revision: u64, observed: u64, events: Seq<UsageEvent>, result: AppendedReplay,
) -> bool {
    let valid = valid_appended(events, state, prior_revision);
    let append_only = forall |i: int| 0 <= i < events.len() ==> #[trigger] events[i].started_at >= observed;
    &&& (result is Refuse) <==> !valid
    &&& (result is FullRead) <==> valid && !append_only
    &&& (result is Replay) <==> valid && append_only
}

pub open spec fn boundary_payload_size_rule(byte_len: usize, result: Result<()>) -> bool {
    if byte_len <= 2_097_152 { result == Ok(()) } else { result == Err(MetricsError::Busy) }
}

pub open spec fn boundary_is_absent_rule(record_present: bool, digest_present: bool, result: bool) -> bool {
    result <==> !(record_present || digest_present)
}

pub open spec fn boundary_binding_rule(actual: Seq<char>, expected: Seq<char>, result: Result<()>) -> bool {
    if actual == expected { result == Ok(()) } else { result == Err(MetricsError::Unavailable) }
}
}
