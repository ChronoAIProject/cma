//! The rules for measured snapshot preparation.
use crate::{
    measured_completeness_rules::optional_measured_text, range::Range,
    report_view_finish_rules::signed_count,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_prepare_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(aligned =>
    ensures measured_prepare_boundary_rule(now, lookback, aligned)
))]
pub fn measured_prepare_boundary(now: u64, lookback: u64) -> u64 {
    let seconds = now.saturating_sub(lookback);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(seconds as int, 60);
    }
    seconds / 60 * 60
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MeasuredPrepareMinute {
    pub minute: u64,
    pub replay: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures measured_prepare_minute_rule(now, capture_start, next_minute, replay_minute, replay_turn, selected)
))]
pub fn measured_prepare_minute(
    now: u64,
    capture_start: u64,
    next_minute: u64,
    replay_minute: u64,
    replay_turn: bool,
) -> Option<MeasuredPrepareMinute> {
    let closed_before = measured_prepare_boundary(now, 120);
    let automatic_floor = measured_prepare_boundary(now, 30 * 86_400);
    let replay_at = replay_minute.max(capture_start.max(automatic_floor));
    let replay = (replay_turn || next_minute >= closed_before) && replay_at < next_minute;
    let minute = if replay { replay_at } else { next_minute };
    if minute >= closed_before {
        return None;
    }
    Some(MeasuredPrepareMinute { minute, replay })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredStoredBinding<'a> {
    pub id: Option<&'a str>,
    pub revision: Option<i64>,
    pub physical_key: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredDecodedBinding<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub physical_key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_prepare_binding_header_rule(stored, decoded, accepted)
))]
pub fn measured_prepare_binding_header(
    stored: &MeasuredStoredBinding<'_>,
    decoded: &MeasuredDecodedBinding<'_>,
) -> bool {
    if !optional_measured_text(stored.id, Some(decoded.id)) {
        return false;
    }
    let Some(revision) = signed_count(decoded.revision) else {
        return false;
    };
    stored.revision == Some(revision)
        && optional_measured_text(stored.physical_key, Some(decoded.physical_key))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredResourceMerge {
    pub use_incoming: bool,
    pub hold: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_prepare_runtime_merge_rule(existing, incoming, plan)
))]
pub fn measured_prepare_runtime_merge(
    existing: (Option<&str>, Option<u64>),
    incoming: (Option<&str>, Option<u64>),
) -> MeasuredResourceMerge {
    if existing.0.is_some()
        && (!optional_measured_text(existing.0, incoming.0) || existing.1 != incoming.1)
    {
        return MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_runtime_incarnations"),
        };
    }
    MeasuredResourceMerge {
        use_incoming: true,
        hold: if incoming.0.is_none() || incoming.1.is_none() {
            Some("logical_runtime_missing")
        } else {
            None
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_prepare_home_merge_rule(existing, incoming, plan)
))]
pub fn measured_prepare_home_merge(
    existing: (Option<&str>, Option<&str>),
    incoming: (Option<&str>, Option<&str>),
) -> MeasuredResourceMerge {
    if existing.0.is_some()
        && (!optional_measured_text(existing.0, incoming.0)
            || !optional_measured_text(existing.1, incoming.1))
    {
        return MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_home_incarnations"),
        };
    }
    MeasuredResourceMerge {
        use_incoming: true,
        hold: if incoming.0.is_none() || incoming.1.is_none() {
            Some("logical_home_missing")
        } else {
            None
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredCaptureSubject<'a> {
    pub stream: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredPrepareResource<'a> {
    pub runtime_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub home_id: Option<&'a str>,
    pub home_generation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredLifecycleCapture<'a> {
    pub subject: MeasuredCaptureSubject<'a>,
    pub time: Range,
    pub source_gap: bool,
    pub running: bool,
    pub disk_gib: u32,
    pub resource: MeasuredPrepareResource<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredLifecycleState<'a> {
    pub resource: MeasuredPrepareResource<'a>,
    pub covered_until: u64,
    pub hold: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredLifecycleStep<'a> {
    pub state: MeasuredLifecycleState<'a>,
    pub compute: Option<Range>,
    pub home: Option<Range>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures measured_prepare_lifecycle_step_rule(subject, window, state, capture, step)
))]
pub fn measured_prepare_lifecycle_step<'a>(
    subject: &MeasuredCaptureSubject<'_>,
    window: Range,
    state: MeasuredLifecycleState<'a>,
    capture: &MeasuredLifecycleCapture<'a>,
) -> Option<MeasuredLifecycleStep<'a>> {
    if capture.subject.stream != subject.stream
        || capture.subject.owner != subject.owner
        || capture.subject.sandbox != subject.sandbox
    {
        return None;
    }
    let time = Range {
        from: capture.time.from.max(window.from),
        to: capture.time.to.min(window.to),
    };
    let runtime = if capture.running {
        measured_prepare_runtime_merge(
            (state.resource.runtime_id, state.resource.runtime_generation),
            (
                capture.resource.runtime_id,
                capture.resource.runtime_generation,
            ),
        )
    } else {
        MeasuredResourceMerge {
            use_incoming: false,
            hold: None,
        }
    };
    let home = if capture.disk_gib > 0 {
        measured_prepare_home_merge(
            (state.resource.home_id, state.resource.home_generation),
            (capture.resource.home_id, capture.resource.home_generation),
        )
    } else {
        MeasuredResourceMerge {
            use_incoming: false,
            hold: None,
        }
    };
    let hold = match (home.hold, runtime.hold) {
        (Some(reason), _) | (None, Some(reason)) => Some(reason),
        (None, None) if capture.source_gap || time.from != state.covered_until => {
            Some("lifecycle_gap")
        }
        (None, None) => state.hold,
    };
    let runtime_source = if runtime.use_incoming {
        capture.resource
    } else {
        state.resource
    };
    let home_source = if home.use_incoming {
        capture.resource
    } else {
        state.resource
    };
    let step = MeasuredLifecycleStep {
        state: MeasuredLifecycleState {
            resource: MeasuredPrepareResource {
                runtime_id: runtime_source.runtime_id,
                runtime_generation: runtime_source.runtime_generation,
                home_id: home_source.home_id,
                home_generation: home_source.home_generation,
            },
            covered_until: time.to,
            hold,
        },
        compute: if capture.running { Some(time) } else { None },
        home: if capture.disk_gib > 0 {
            Some(time)
        } else {
            None
        },
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(measured_capture_resources_rule(capture, state.resource, step.state.resource, runtime, home));
        assert(step.state.hold == measured_capture_step_hold(capture, time, state, runtime, home));
        assert(exists |runtime: MeasuredResourceMerge, home: MeasuredResourceMerge|
            measured_capture_resources_rule(capture, state.resource, step.state.resource, runtime, home)
            && step.state.hold == measured_capture_step_hold(capture, time, state, runtime, home));
    }
    Some(step)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredPreparedLifecycle<'a> {
    pub resource: MeasuredPrepareResource<'a>,
    pub hold: Option<&'static str>,
    pub compute: Vec<Range>,
    pub home: Vec<Range>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(prepared =>
    ensures measured_prepare_lifecycle_rule(subject, window, captures@, prepared)
))]
pub fn measured_prepare_lifecycle<'a>(
    subject: &MeasuredCaptureSubject<'_>,
    window: Range,
    captures: &[MeasuredLifecycleCapture<'a>],
) -> Option<MeasuredPreparedLifecycle<'a>> {
    let mut state = MeasuredLifecycleState {
        resource: MeasuredPrepareResource {
            runtime_id: None,
            runtime_generation: None,
            home_id: None,
            home_generation: None,
        },
        covered_until: window.from,
        hold: None,
    };
    let mut compute = Vec::new();
    let mut home = Vec::new();
    let mut i = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost mut trace = Seq::<MeasuredLifecycleStep<'a>>::empty(); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= captures.len(),
            trace.len() == i,
            measured_lifecycle_trace(subject, window, captures@, trace),
            measured_lifecycle_state_before(window, trace, i as int) == state,
            compute@ == measured_lifecycle_compute(trace),
            home@ == measured_lifecycle_home(trace),
        decreases captures.len() - i,
    ))]
    while i < captures.len() {
        let Some(step) = measured_prepare_lifecycle_step(subject, window, state, &captures[i])
        else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!measured_capture_subject_matches(subject, &captures@[i as int].subject));
            }
            return None;
        };
        if let Some(range) = step.compute {
            compute.push(range);
        }
        if let Some(range) = step.home {
            home.push(range);
        }
        state = step.state;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let before = trace;
            trace = before.push(step);
            assert(trace.drop_last() =~= before);
            assert(trace.last() == step);
            assert forall |j: int| 0 <= j < trace.len() implies
                #[trigger] measured_prepare_lifecycle_step_rule(subject, window,
                    measured_lifecycle_state_before(window, trace, j), &captures@[j], Some(trace[j])) by {
                if j < before.len() {
                    assert(trace[j] == before[j]);
                    if j > 0 {
                        assert(trace[j - 1] == before[j - 1]);
                    }
                } else {
                    assert(j == i);
                    assert(measured_lifecycle_state_before(window, trace, j)
                        == measured_lifecycle_state_before(window, before, j));
                }
            }
            reveal_with_fuel(measured_lifecycle_compute, 2);
            reveal_with_fuel(measured_lifecycle_home, 2);
        }
        i += 1;
    }
    Some(MeasuredPreparedLifecycle {
        resource: state.resource,
        hold: if state.covered_until == window.to {
            state.hold
        } else {
            Some("lifecycle_incomplete")
        },
        compute,
        home,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredPrepareSource<'a> {
    pub epoch: &'a str,
    pub owner: &'a str,
    pub namespace: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_prepare_source_rule(expected, actual, accepted)
))]
pub fn measured_prepare_source(
    expected: &MeasuredPrepareSource<'_>,
    actual: &MeasuredPrepareSource<'_>,
) -> bool {
    expected.epoch == actual.epoch
        && expected.owner == actual.owner
        && expected.namespace == actual.namespace
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures measured_prepare_revision_rule(revision, selected)
))]
pub fn measured_prepare_revision(revision: i64) -> Option<i64> {
    if revision < 0 {
        None
    } else {
        Some(revision)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_prepare_inventory_rule(count, reserve_next, accepted)
))]
pub fn measured_prepare_inventory(count: usize, reserve_next: bool) -> bool {
    count <= 64 && (!reserve_next || count < 64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures measured_bridge_resource_match_rule(existing, incoming, home, matches)
))]
pub fn measured_bridge_resource_match(
    existing: MeasuredPrepareResource<'_>,
    incoming: MeasuredPrepareResource<'_>,
    home: bool,
) -> bool {
    if home {
        optional_measured_text(existing.home_id, incoming.home_id)
            && optional_measured_text(existing.home_generation, incoming.home_generation)
    } else {
        optional_measured_text(existing.runtime_id, incoming.runtime_id)
            && existing.runtime_generation == incoming.runtime_generation
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures measured_prepare_retained_resource_rule(captures@, incoming, home, matches)
))]
pub fn measured_prepare_retained_resource(
    captures: &[MeasuredPrepareResource<'_>],
    incoming: MeasuredPrepareResource<'_>,
    home: bool,
) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= captures.len(),
            forall |j: int| 0 <= j < i
                ==> measured_bridge_resource_match_rule(#[trigger] captures@[j], incoming, home, false),
        decreases captures.len() - i,
    ))]
    while i < captures.len() {
        if measured_bridge_resource_match(captures[i], incoming, home) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(measured_bridge_resource_match_rule(captures@[i as int], incoming, home, true));
            }
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredPrepareBridgeBinding<'a> {
    pub id: &'a str,
    pub physical_key: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MeasuredPrepareBridgePlan {
    pub merge_resource: bool,
    pub retain_proof: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_prepare_bridge_rule(binding, bridge, current, incoming, captures@, home, plan)
))]
pub fn measured_prepare_bridge(
    binding: &MeasuredPrepareBridgeBinding<'_>,
    bridge: &MeasuredPrepareBridgeBinding<'_>,
    current: MeasuredPrepareResource<'_>,
    incoming: MeasuredPrepareResource<'_>,
    captures: &[MeasuredPrepareResource<'_>],
    home: bool,
) -> MeasuredPrepareBridgePlan {
    let current_matches = measured_bridge_resource_match(current, incoming, home);
    let retained_matches = measured_prepare_retained_resource(captures, incoming, home);
    MeasuredPrepareBridgePlan {
        merge_resource: !current_matches && retained_matches,
        retain_proof: (current_matches || retained_matches)
            && binding.id == bridge.id
            && binding.physical_key == bridge.physical_key
            && binding.sandbox == bridge.sandbox
            && binding.owner == bridge.owner,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires minute as int + after as int <= u64::MAX as int,
    ensures measured_prepare_endpoint_rule(minute, after, end)
))]
pub fn measured_prepare_endpoint(minute: u64, after: u64) -> u64 {
    minute + after
}

#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    requires minute <= u64::MAX - 180,
    ensures measured_prepare_query_range_rule(minute, window)
))]
pub fn measured_prepare_query_range(minute: u64) -> Range {
    Range {
        from: minute.saturating_sub(120),
        to: measured_prepare_endpoint(minute, 180),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(local =>
    ensures measured_prepare_local_binding_rule(subject, owner, candidate_subject, candidate_owner, local)
))]
pub fn measured_prepare_local_binding(
    subject: &str,
    owner: &str,
    candidate_subject: &str,
    candidate_owner: &str,
) -> bool {
    subject == candidate_subject && owner == candidate_owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures measured_prepare_next_segment_rule(id, candidates@, start, selected)
))]
pub fn measured_prepare_next_segment(id: &str, candidates: &[&str], start: usize) -> Option<usize> {
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= index,
            forall |i: int| start <= i < index && i < candidates.len()
                ==> (#[trigger] candidates@[i])@ != id@,
        decreases candidates.len() as int - index as int,
    ))]
    while index < candidates.len() {
        if candidates[index] == id {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures measured_prepare_segment_indices_rule(id, candidates@, candidates@.len() as int, selected@)
))]
pub fn measured_prepare_segment_indices(id: &str, candidates: &[&str]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start <= candidates.len(),
            measured_prepare_segment_indices_rule(id, candidates@, start as int, selected@),
        decreases candidates.len() - start,
    ))]
    while start < candidates.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = selected@; }
        match measured_prepare_next_segment(id, candidates, start) {
            Some(index) => {
                selected.push(index);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |i: usize| i <= index implies
                        (#[trigger] selected@.contains(i)) == (candidates@[i as int]@ == id@)
                    by {
                        vstd::seq_lib::lemma_seq_contains_after_push(before, index, i);
                        if i >= start {
                            if before.contains(i) {
                                let j = choose |j: int| 0 <= j < before.len() && before[j] == i;
                                assert(before[j] < start);
                            }
                            if i < index {
                                assert(candidates@[i as int]@ != id@);
                            }
                        }
                    }
                }
                start = index + 1;
            }
            None => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |i: usize| i < candidates.len() implies
                        (#[trigger] selected@.contains(i)) == (candidates@[i as int]@ == id@)
                    by {
                        if i >= start {
                            assert(candidates@[i as int]@ != id@);
                            if before.contains(i) {
                                let j = choose |j: int| 0 <= j < before.len() && before[j] == i;
                                assert(before[j] < start);
                            }
                        }
                    }
                }
                start = candidates.len();
            }
        }
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_spec(segment =>
    ensures measured_prepare_segment_rule(from, until, observed, proof_from, proof_until, segment)
))]
pub fn measured_prepare_segment(
    from: u64,
    until: Option<u64>,
    observed: u64,
    proof_from: u64,
    proof_until: u64,
) -> Range {
    let start = from.max(proof_from);
    let end = until.unwrap_or(observed).min(proof_until).max(start);
    Range {
        from: start,
        to: end,
    }
}
