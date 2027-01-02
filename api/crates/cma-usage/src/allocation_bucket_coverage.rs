//! Coverage decisions for retained allocation inputs.
use crate::sandbox_metrics::{MetricsError, Range, Result};
use crate::sandbox_usage::{Allocation, SandboxUsage, UsageEvent, UsageEventKind, UsageTotals};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_bucket_coverage_spec.rs");

/// Capture the source range and the scope observation retained with its events.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BoundarySource {
    pub queried_to: u64,
    pub scope_valid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_start_rule(day, requested_start, result)
))]
pub fn check_bucket_start(day: u64, requested_start: u64) -> Result<()> {
    if requested_start < day {
        Err(MetricsError::Unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_range_rule(day, requested, result)
))]
pub fn check_bucket_range(day: Range, requested: Range) -> Result<()> {
    if requested.from < day.from || requested.to > day.to || requested.from >= requested.to {
        Err(MetricsError::Unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bucket_prepared_rule(day_end, stored, live_revision, observed, boundary, result)
))]
pub fn bucket_prepared(
    day_end: u64,
    stored: u64,
    live_revision: u64,
    observed: u64,
    boundary: Option<BoundarySource>,
) -> bool {
    match boundary {
        None => false,
        Some(boundary) => {
            boundary.queried_to == day_end && (stored == live_revision || observed >= day_end)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures projection_prefix_rule(
        has_continuity, boundary, requested_end, observed, stored, live_revision, result,
    )
))]
pub fn retained_projection_prefix(
    has_continuity: bool,
    boundary: Option<BoundarySource>,
    requested_end: u64,
    observed: u64,
    stored: u64,
    live_revision: u64,
) -> bool {
    if !has_continuity {
        return false;
    }
    let Some(boundary) = boundary else {
        return false;
    };
    boundary.scope_valid
        && (boundary.queried_to >= requested_end || boundary.queried_to >= observed)
        && (stored == live_revision || observed >= requested_end)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures delta_prefix_rule(
        lifecycle, has_continuity, boundary, day_end, observed, stored, live_revision, result,
    )
))]
pub fn retained_delta_prefix(
    lifecycle: (bool, bool),
    has_continuity: bool,
    boundary: Option<BoundarySource>,
    day_end: u64,
    observed: u64,
    stored: u64,
    live_revision: u64,
) -> Option<u64> {
    let Some(boundary) = boundary else {
        return None;
    };
    if lifecycle.0 != lifecycle.1
        || !has_continuity
        || stored >= live_revision
        || !boundary.scope_valid
        || boundary.queried_to < observed.min(day_end)
    {
        return None;
    }
    Some(stored)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures baseline_change_rule(stored, live, result)
))]
pub fn baseline_change(stored: (u64, bool), live: (u64, bool)) -> Result<bool> {
    if stored.1 == live.1 {
        return Ok(true);
    }
    if stored.1 && !live.1 && stored.0 < live.0 {
        return Ok(false);
    }
    Err(MetricsError::Unavailable)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AllocationSource<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub created: u64,
    pub tracking: u64,
    pub observed: u64,
    pub revision: u64,
    pub sequence: u64,
    pub source_revision: u64,
    pub complete_lifecycle: bool,
    pub allocation: &'a Allocation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedCoverage<'a> {
    pub source: AllocationSource<'a>,
    pub projected_tail: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_source_rule(bucket, live, result)
))]
pub fn retained_source(bucket: &RetainedCoverage<'_>, live: &SandboxUsage) -> Result<Option<bool>> {
    let stored = &bucket.source;
    if stored.sandbox != live.sandbox_id.0.as_str()
        || stored.owner != live.owner.0.as_str()
        || stored.created != live.created_at
        || stored.tracking != live.tracking_started_at
    {
        return Err(MetricsError::Unavailable);
    }
    let baseline = baseline_change(
        (stored.revision, stored.complete_lifecycle),
        (live.revision, live.complete_lifecycle),
    )?;
    if stored.revision == live.revision {
        if stored.sequence != live.source_seq
            || stored.source_revision != live.source_revision
            || stored.observed != live.last_observed_at
            || !same_allocation(stored.allocation, &live.allocation)
        {
            return Err(MetricsError::Unavailable);
        }
        return Ok(Some(
            bucket.projected_tail == 0
                || same_allocation(&live.current_allocation(), &live.allocation),
        ));
    }
    if stored.revision < live.revision
        && (stored.observed > live.last_observed_at
            || stored.sequence > live.source_seq
            || stored.source_revision > live.source_revision)
    {
        return Err(MetricsError::Unavailable);
    }
    if !baseline {
        return Ok(Some(false));
    }
    Ok(None)
}

/// Decide historical coverage once source identity and the baseline are known.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures historical_coverage_rule(
        bucket, live, day, cutoff, boundary_cutoff, complete, result,
    )
))]
pub fn historical_coverage(
    bucket: &RetainedCoverage<'_>,
    live: &SandboxUsage,
    day: Range,
    cutoff: u64,
    boundary_cutoff: Option<u64>,
    complete: bool,
) -> bool {
    let stored = &bucket.source;
    // A closed day stays reusable even if some of its observed usage is unknown.
    let closed = stored.observed >= day.to && (cutoff == day.to || boundary_cutoff == Some(day.to));
    stored.revision < live.revision
        && stored.observed <= live.last_observed_at
        && (stored.observed > day.from || live.created_at >= day.from)
        && (complete || closed)
        && bucket.projected_tail == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures allocation_equality_rule(left, right, result)
))]
pub fn same_allocation(left: &Allocation, right: &Allocation) -> bool {
    left.running == right.running
        && left.cpu_millis == right.cpu_millis
        && left.memory_mib == right.memory_mib
        && left.disk_gib == right.disk_gib
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
pub struct BoundaryEvent {
    pub revision: u64,
    pub kind: UsageEventKind,
    pub started_at: u64,
    pub ended_at: u64,
    pub allocation: Allocation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PrefixBounds {
    pub day: Range,
    pub cutoff: u64,
    pub observed: u64,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_event_scope_rule(state, events@, result)
))]
pub fn retained_event_scope(state: &SandboxUsage, events: &[UsageEvent]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] event_has_scope(state, &events@[i]),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        let event = &events[index];
        if event.sandbox_id.0.as_str() != state.sandbox_id.0.as_str()
            || event.owner.0.as_str() != state.owner.0.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!event_has_scope(state, &events@[index as int]));
                assert(exists |i: int| 0 <= i < events@.len()
                    && !#[trigger] event_has_scope(state, &events@[i])) by {
                    let i = index as int;
                    assert(0 <= i < events@.len());
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_event_rule(day, end, result)
))]
pub fn boundary_event_selected(day: u64, end: u64) -> bool {
    end > day
}

/// The retained event selection and cutoff stored together by the boundary writer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BoundaryCapture {
    pub source: BoundarySource,
    pub events: Vec<BoundaryEvent>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_capture_rule(state, events@, day, queried_to, &result)
))]
pub fn capture_boundary(
    state: &SandboxUsage,
    events: &[UsageEvent],
    day: u64,
    queried_to: u64,
) -> BoundaryCapture {
    let scope_valid = retained_event_scope(state, events);
    let source = BoundarySource {
        queried_to,
        scope_valid,
    };
    let mut kept = Vec::new();
    if scope_valid {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= events.len(),
                retained_event_scope_rule(state, events@, scope_valid),
                kept@ =~= compact_prefix(events@.take(index as int), day),
            decreases events.len() - index,
        ))]
        while index < events.len() {
            let event = &events[index];
            let keep = boundary_event_selected(day, event.ended_at);
            if keep {
                kept.push(BoundaryEvent {
                    revision: event.revision,
                    kind: event.kind,
                    started_at: event.started_at,
                    ended_at: event.ended_at,
                    allocation: event.allocation.clone(),
                });
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let prefix = events@.take(index as int);
                let next = events@.take(index as int + 1);
                assert(next =~= prefix.push(*event));
                assert(compact_prefix(next, day) =~= if keep {
                    compact_prefix(prefix, day).push(compact_event(*event))
                } else {
                    compact_prefix(prefix, day)
                }) by {
                    reveal(Seq::filter);
                    let select = |e: UsageEvent| e.ended_at > day;
                    assert(next.drop_last() =~= prefix);
                    assert(next.last() == *event);
                    let selected = prefix.filter(select);
                    if keep {
                        let compact = |e: UsageEvent| compact_event(e);
                        let mapped = selected.push(*event).map_values(compact);
                        let extended = selected.map_values(compact).push(compact_event(*event));
                        assert(mapped =~= extended) by {
                            assert forall |i: int| 0 <= i < mapped.len()
                                implies #[trigger] mapped[i] == extended[i]
                            by {
                                if i < selected.len() {
                                    assert(selected.push(*event)[i] == selected[i]);
                                }
                            }
                        }
                    }
                }
                if keep {
                    assert(kept@.last() == compact_event(*event));
                }
            }
            index += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(events@.take(index as int) =~= events@);
        }
    }
    BoundaryCapture {
        source,
        events: kept,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_expansion_rule(state, events@, result@)
))]
pub fn expand_boundary(state: &SandboxUsage, events: &[BoundaryEvent]) -> Vec<UsageEvent> {
    let mut output = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(), output@.len() == index,
            forall |i: int| 0 <= i < index ==> expanded_event(state, &events@[i], #[trigger] &output@[i])
                && output@[i].revision == events@[i].revision,
        decreases events.len() - index,
    ))]
    while index < events.len() {
        let e = &events[index];
        output.push(UsageEvent {
            sandbox_id: state.sandbox_id.clone(),
            owner: state.owner.clone(),
            revision: e.revision,
            kind: e.kind,
            started_at: e.started_at,
            ended_at: e.ended_at,
            allocation: e.allocation.clone(),
            // The allocation projector does not use the remaining ledger fields.
            source_seq: 0,
            next_allocation: e.allocation.clone(),
            status: String::new(),
            quantity: UsageTotals {
                uptime_seconds: 0,
                cpu_millis_seconds: 0,
                memory_mib_seconds: 0,
                disk_gib_seconds: 0,
            },
        });
        index += 1;
    }
    output
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures validate_prefix_rule(bounds, source, events@, result)
))]
pub fn validate_retained_prefix(
    bounds: PrefixBounds,
    source: BoundarySource,
    events: &[BoundaryEvent],
) -> Result<()> {
    if source.queried_to < bounds.cutoff
        || source.queried_to > bounds.day.to
        || events.len() > 100_000
        || (!source.scope_valid && !events.is_empty())
    {
        return Err(MetricsError::Unavailable);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= events.len(),
            forall |i: int| 0 <= i < index ==> valid_event(#[trigger] events@[i], bounds, source)
                && (i > 0 ==> events@[i - 1].revision < events@[i].revision),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        let event = &events[index];
        if event.revision > bounds.revision
            || event.started_at > event.ended_at
            || event.ended_at > bounds.observed
            || event.ended_at <= bounds.day.from
            || event.started_at >= source.queried_to
            || (index != 0 && events[index - 1].revision >= event.revision)
        {
            return Err(MetricsError::Unavailable);
        }
        index += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AppendedReplay {
    Refuse,
    FullRead,
    Replay,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures appended_input_rule(state, prior_revision, appended@, result)
))]
pub fn valid_appended_input(
    state: &SandboxUsage,
    prior_revision: u64,
    appended: &[UsageEvent],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= appended.len(),
            forall |i: int| 0 <= i < index ==> valid_append(#[trigger] &appended@[i], state, prior_revision)
                && (i > 0 ==> appended@[i - 1].revision < appended@[i].revision),
        decreases appended.len() - index,
    ))]
    while index < appended.len() {
        let event = &appended[index];
        if event.sandbox_id.0.as_str() != state.sandbox_id.0.as_str()
            || event.revision <= prior_revision
            || event.revision > state.revision
            || event.started_at > event.ended_at
            || event.ended_at > state.last_observed_at
            || (index != 0 && appended[index - 1].revision >= event.revision)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!valid_appended(appended@, state, prior_revision)) by {
                    if valid_appended(appended@, state, prior_revision) {
                        assert(valid_append(&appended@[index as int], state, prior_revision));
                    }
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures append_overlap_rule(prior_observed, appended@, result)
))]
pub fn append_overlaps(prior_observed: u64, appended: &[UsageEvent]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= appended.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] appended@[i].started_at >= prior_observed,
        decreases appended.len() - index,
    ))]
    while index < appended.len() {
        if appended[index].started_at < prior_observed {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < appended@.len()
                    && #[trigger] appended@[i].started_at < prior_observed) by {
                    let i = index as int;
                    assert(0 <= i < appended@.len());
                }
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures appended_replay_rule(state, prior_revision, prior_observed, appended@, result)
))]
pub fn appended_replay(
    state: &SandboxUsage,
    prior_revision: u64,
    prior_observed: u64,
    appended: &[UsageEvent],
) -> AppendedReplay {
    if !valid_appended_input(state, prior_revision, appended) {
        return AppendedReplay::Refuse;
    }
    if append_overlaps(prior_observed, appended) {
        AppendedReplay::FullRead
    } else {
        AppendedReplay::Replay
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_payload_size_rule(byte_len, result)
))]
pub fn validate_boundary_payload_size(byte_len: usize) -> Result<()> {
    if byte_len > 2 * 1024 * 1024 {
        Err(MetricsError::Busy)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_is_absent_rule(record_present, digest_present, result)
))]
pub fn boundary_is_absent(record_present: bool, digest_present: bool) -> bool {
    !record_present && !digest_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures boundary_binding_rule(actual@, expected@, result)
))]
pub fn validate_boundary_binding(actual: &str, expected: &str) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}
