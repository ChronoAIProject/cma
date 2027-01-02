//! Admission to comparing prior and replacement measured evidence.
use crate::measured_completeness_rules::{
    measured_manifest_scope, MeasuredManifestScope, MeasuredRebuildScope,
};
use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_replay_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredRefreshStage<Previous, Frozen> {
    Initial,
    Corrupt,
    Unavailable,
    Compare { previous: Previous, frozen: Frozen },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_refresh_stage_rule(predecessor, previous, complete, frozen, result)
))]
pub fn measured_refresh_stage<Head, Previous, Frozen>(
    predecessor: Option<Head>,
    previous: Option<Previous>,
    complete: bool,
    frozen: Option<Frozen>,
) -> MeasuredRefreshStage<Previous, Frozen> {
    if predecessor.is_none() {
        return MeasuredRefreshStage::Initial;
    }
    let Some(previous) = previous else {
        return MeasuredRefreshStage::Corrupt;
    };
    if !complete {
        return MeasuredRefreshStage::Unavailable;
    }
    match frozen {
        Some(frozen) => MeasuredRefreshStage::Compare { previous, frozen },
        None => MeasuredRefreshStage::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayManifest<'a> {
    pub scope: MeasuredManifestScope<'a>,
    pub fact_minute: u64,
    pub issuer: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayTarget<'a> {
    pub scope: MeasuredRebuildScope<'a>,
    pub issuer: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_replay_scope_rule(manifest, target, accepted)
))]
pub fn measured_replay_scope(
    manifest: &MeasuredReplayManifest<'_>,
    target: &MeasuredReplayTarget<'_>,
) -> bool {
    measured_manifest_scope(&manifest.scope, &target.scope)
        && manifest.fact_minute == target.scope.minute
        && manifest.issuer == target.issuer
        && manifest.sandbox == target.sandbox
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasuredRefreshMetric {
    Retained,
    CheckSupport,
    RequireInvalidation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures measured_refresh_metric_rule(old_coverage, new_coverage, old_quantity, new_quantity, decision)
))]
pub fn measured_refresh_metric(
    old_coverage: u128,
    new_coverage: u128,
    old_quantity: Option<&str>,
    new_quantity: Option<&str>,
) -> MeasuredRefreshMetric {
    if new_coverage < old_coverage {
        return MeasuredRefreshMetric::RequireInvalidation;
    }
    match (old_quantity, new_quantity) {
        (None, _) => MeasuredRefreshMetric::Retained,
        (Some(_), None) => MeasuredRefreshMetric::RequireInvalidation,
        (Some(_), Some(_)) => MeasuredRefreshMetric::CheckSupport,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayBinding<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub physical_key: String,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub home: bool,
    pub verified: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(relevant =>
    ensures replay_binding_relevant_rule(binding, sandbox, owner, metric, relevant)
))]
pub fn replay_binding_relevant(
    binding: &MeasuredReplayBinding<'_>,
    sandbox: &str,
    owner: &str,
    metric: usize,
) -> bool {
    binding.verified
        && binding.home == (metric == 2)
        && binding.sandbox == sandbox
        && binding.owner == owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(revokes =>
    ensures replay_binding_revokes_rule(previous, current, revokes)
))]
pub fn replay_binding_revokes(
    previous: &MeasuredReplayBinding<'_>,
    current: &MeasuredReplayBinding<'_>,
) -> bool {
    !current.verified
        && current.revision > previous.revision
        && current.id == previous.id
        && current.physical_key == previous.physical_key
        && current.sandbox == previous.sandbox
        && current.owner == previous.owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(invalidated =>
    ensures measured_bindings_invalidated_rule(previous@, current@, sandbox, owner, metric, invalidated)
))]
pub fn measured_bindings_invalidated(
    previous: &[MeasuredReplayBinding<'_>],
    current: &[MeasuredReplayBinding<'_>],
    sandbox: &str,
    owner: &str,
    metric: usize,
) -> bool {
    let mut found_relevant = false;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= previous.len(),
            found_relevant == (exists |p: int| 0 <= p < i
                && replay_binding_relevant_rule(#[trigger] &previous@[p], sandbox, owner, metric, true)),
            forall |p: int| 0 <= p < i
                && replay_binding_relevant_rule(#[trigger] &previous@[p], sandbox, owner, metric, true)
                ==> replay_has_revocation(&previous@[p], current@, current.len() as int),
        decreases previous.len() - i
    ))]
    while i < previous.len() {
        let retained = &previous[i];
        if replay_binding_relevant(retained, sandbox, owner, metric) {
            found_relevant = true;
            let mut j = 0;
            let mut revoked = false;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant
                    j <= current.len(),
                    revoked == replay_has_revocation(retained, current@, j as int),
                decreases current.len() - j
            ))]
            while j < current.len() && !revoked {
                revoked = replay_binding_revokes(retained, &current[j]);
                j += 1;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if revoked {
                    let witness = choose |n: int| 0 <= n < j
                        && replay_binding_revokes_rule(retained, #[trigger] &current@[n], true);
                    assert(replay_has_revocation(retained, current@, current.len() as int)) by {
                        assert(0 <= witness < current.len());
                        assert(replay_binding_revokes_rule(retained, &current@[witness], true));
                    }
                }
            }
            if !revoked {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!replay_has_revocation(&previous@[i as int], current@, current.len() as int));
                    assert(replay_binding_relevant_rule(&previous@[i as int], sandbox, owner, metric, true));
                }
                return false;
            }
        }
        i += 1;
    }
    found_relevant
}

#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires replay_ranges_ordered(replacement@)
    ensures replay_covers_rule(target, replacement@, covered)
))]
pub fn replay_covers(target: Range, replacement: &[Range]) -> bool {
    let mut through = target.from;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= replacement.len(),
            replay_ranges_ordered(replacement@),
            target.from <= through,
            replay_covered_prefix(replacement@, i as int, target.from, through),
            forall |j: int| 0 <= j < i ==> (#[trigger] replacement@[j]).to <= through,
        decreases replacement.len() - i
    ))]
    while i < replacement.len() && through < target.to {
        let range = replacement[i];
        if range.from > through {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |j: int| 0 <= j < replacement.len() implies
                    !replay_range_contains(#[trigger] replacement@[j], through as int) by {
                    if j >= i {
                        if j > i {
                            assert(replacement@[i as int].from <= replacement@[j].from);
                        }
                        assert(replacement@[j].from > through);
                    }
                }
                assert(!replay_ranges_contain(replacement@, replacement.len() as int, through as int));
            }
            return false;
        }
        let next = through.max(range.to);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |point: int| target.from <= point < next implies
                #[trigger] replay_ranges_contain(replacement@, i as int + 1, point) by {
                if point < through {
                    assert(replay_ranges_contain(replacement@, i as int, point));
                    let j = choose |j: int| 0 <= j < i
                        && replay_range_contains(#[trigger] replacement@[j], point);
                    assert(replay_range_contains(replacement@[j], point));
                } else {
                    assert(replay_range_contains(replacement@[i as int], point));
                }
            }
        }
        through = next;
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if through >= target.to {
            assert forall |point: int| target.from <= point < target.to implies
                #[trigger] replay_ranges_contain(replacement@, replacement.len() as int, point) by {
                assert(replay_ranges_contain(replacement@, i as int, point));
                let j = choose |j: int| 0 <= j < i
                    && replay_range_contains(#[trigger] replacement@[j], point);
                assert(replay_range_contains(replacement@[j], point));
            }
        } else {
            assert(i == replacement.len());
            assert forall |j: int| 0 <= j < replacement.len() implies
                !replay_range_contains(#[trigger] replacement@[j], through as int) by {
                assert(replacement@[j].to <= through);
            }
            assert(!replay_ranges_contain(replacement@, replacement.len() as int, through as int));
        }
    }
    through >= target.to
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayAssignment<'a> {
    pub binding: MeasuredReplayBinding<'a>,
    pub deployment: &'a str,
    pub native_sandbox_uid: &'a str,
    pub pod_name: Option<&'a str>,
    pub pod_uid: Option<&'a str>,
    pub volume_name: &'a str,
    pub volume_uid: &'a str,
    pub claim_uid: &'a str,
    pub runtime_container_id: Option<&'a str>,
    pub restart_count: Option<i32>,
    pub runtime_generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures replay_same_assignment_rule(previous, current, matches)
))]
pub fn replay_same_assignment(
    previous: &MeasuredReplayAssignment<'_>,
    current: &MeasuredReplayAssignment<'_>,
) -> bool {
    use crate::measured_completeness_rules::optional_measured_text;

    current.binding.revision >= previous.binding.revision
        && previous.binding.home == current.binding.home
        && previous.binding.physical_key == current.binding.physical_key
        && previous.deployment == current.deployment
        && previous.native_sandbox_uid == current.native_sandbox_uid
        && optional_measured_text(previous.pod_name, current.pod_name)
        && optional_measured_text(previous.pod_uid, current.pod_uid)
        && previous.volume_name == current.volume_name
        && previous.volume_uid == current.volume_uid
        && previous.claim_uid == current.claim_uid
        && previous.binding.sandbox == current.binding.sandbox
        && previous.binding.owner == current.binding.owner
        && optional_measured_text(previous.runtime_container_id, current.runtime_container_id)
        && previous.restart_count == current.restart_count
        && previous.runtime_generation == current.runtime_generation
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures replay_sample_key_rule(bits, key)))]
pub fn replay_sample_key(bits: u64) -> u64 {
    let sign = 0x8000_0000_0000_0000u64;
    if bits >= sign {
        u64::MAX - bits + 1
    } else {
        sign + bits
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplaySegment<'a, Segment> {
    pub id: &'a str,
    pub value: Segment,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures replay_first_segment_rule(segments@, binding, found)
))]
pub fn replay_first_segment<'a, Segment>(
    segments: &'a [MeasuredReplaySegment<'_, Segment>],
    binding: &str,
) -> Option<&'a Segment> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= segments.len(),
            forall |j: int| 0 <= j < i ==> (#[trigger] segments@[j]).id@ != binding@,
        decreases segments.len() - i
    ))]
    while i < segments.len() {
        if segments[i].id == binding {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(segments@[i as int].id@ == binding@);
            }
            return Some(&segments[i].value);
        }
        i += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredReplayWitness<'a> {
    Physical,
    Observation(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures replay_support_successor_rule(previous_id, previous, current_id, current, witness, accepted)
))]
pub fn replay_support_successor(
    previous_id: &str,
    previous: &MeasuredReplayAssignment<'_>,
    current_id: &str,
    current: &MeasuredReplayAssignment<'_>,
    witness: MeasuredReplayWitness<'_>,
) -> bool {
    if previous_id != current_id {
        return false;
    }
    let matches_witness = match witness {
        MeasuredReplayWitness::Physical => current.binding.verified,
        MeasuredReplayWitness::Observation(binding_id) => current.binding.id == binding_id,
    };
    matches_witness && replay_same_assignment(previous, current)
}

#[cfg_attr(verus_keep_ghost, verus_spec(amount =>
    ensures measured_replay_decimal_rule(bytes@, amount)
))]
pub fn measured_replay_decimal(bytes: &[u8]) -> Option<u128> {
    let start = if !bytes.is_empty() && bytes[0] == b'+' {
        1
    } else {
        0
    };
    if start == bytes.len() {
        return None;
    }
    let mut i = start;
    let mut value = 0u128;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            start as int == measured_replay_decimal_start(bytes@),
            start < bytes.len(),
            start <= i <= bytes.len(),
            forall |j: int| start <= j < i ==> b'0' <= #[trigger] bytes@[j] <= b'9',
            forall |j: int| start <= j <= i
                ==> #[trigger] decimal_prefix(bytes@.subrange(start as int, j)) <= u128::MAX,
            value as int == decimal_prefix(bytes@.subrange(start as int, i as int)),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !(b'0' <= byte && byte <= b'9') {
            return None;
        }
        let digit = (byte - b'0') as u128;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let next = bytes@.subrange(start as int, i as int + 1);
            assert(next.drop_last() =~= bytes@.subrange(start as int, i as int));
            assert(next.last() == bytes@[i as int]);
            reveal_with_fuel(decimal_prefix, 2);
            assert(decimal_prefix(next) == value as int * 10 + digit as int);
        }
        let tens = u128::MAX / 10;
        let units = u128::MAX % 10;
        if value > tens || value == tens && digit > units {
            return None;
        }
        value = value * 10 + digit;
        i += 1;
    }
    Some(value)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredPhysicalSupport<'a> {
    pub original_id: &'a str,
    pub assignment: MeasuredReplayAssignment<'a>,
    pub range: Range,
}

#[cfg_attr(verus_keep_ghost, verus_spec(ranges =>
    requires replay_physical_ordered(current@)
    ensures replay_physical_ranges_rule(retained, current@, ranges@)
))]
pub fn replay_physical_ranges(
    retained: &MeasuredPhysicalSupport<'_>,
    current: &[MeasuredPhysicalSupport<'_>],
) -> Vec<Range> {
    let mut ranges = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= current.len(),
            replay_physical_ordered(current@),
            replay_physical_ranges_rule(retained, current@.take(i as int), ranges@),
            i < current.len() ==> forall |j: int| 0 <= j < ranges.len()
                ==> (#[trigger] ranges@[j]).from <= current@[i as int].range.from,
        decreases current.len() - i,
    ))]
    while i < current.len() {
        let row = &current[i];
        let matches = replay_support_successor(
            retained.original_id,
            &retained.assignment,
            row.original_id,
            &row.assignment,
            MeasuredReplayWitness::Physical,
        );
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = ranges@; }
        if matches {
            ranges.push(row.range);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = current@.take(i as int);
            let next = current@.take(i as int + 1);
            assert(next.drop_last() =~= prefix);
            assert(next.last() == *row);
            assert forall |point: int|
                #[trigger] replay_ranges_contain(ranges@, ranges.len() as int, point)
                    == replay_physical_point(retained, next, point) by {
                let added = matches && replay_range_contains(row.range, point);
                assert(replay_physical_point(retained, next, point)
                    == (replay_physical_point(retained, prefix, point) || added)) by {
                    assert(next =~= prefix.push(*row));
                }
                if matches {
                    assert(ranges@ =~= before.push(row.range));
                    if replay_ranges_contain(ranges@, ranges.len() as int, point) {
                        let j = choose |j: int| 0 <= j < ranges.len()
                            && replay_range_contains(#[trigger] ranges@[j], point);
                        if j < before.len() {
                            assert(before[j] == ranges@[j]);
                            assert(replay_ranges_contain(before, before.len() as int, point));
                        } else {
                            assert(j == before.len());
                            assert(ranges@[j] == row.range);
                        }
                    }
                    if replay_ranges_contain(before, before.len() as int, point) {
                        let j = choose |j: int| 0 <= j < before.len()
                            && replay_range_contains(#[trigger] before[j], point);
                        assert(ranges@[j] == before[j]);
                        assert(replay_ranges_contain(ranges@, ranges.len() as int, point));
                    }
                    if added {
                        assert(ranges@[before.len() as int] == row.range);
                        assert(replay_ranges_contain(ranges@, ranges.len() as int, point));
                    }
                }
            }
            assert(replay_ranges_ordered(ranges@));
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(current@.take(i as int) =~= current@); }
    ranges
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    requires replay_physical_ordered(current@)
    ensures replay_retains_physical_rule(previous@, current@, sandbox, owner, metric, retained)
))]
pub fn replay_retains_physical(
    previous: &[MeasuredPhysicalSupport<'_>],
    current: &[MeasuredPhysicalSupport<'_>],
    sandbox: &str,
    owner: &str,
    metric: usize,
) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= previous.len(),
            replay_physical_ordered(current@),
            replay_retains_physical_rule(previous@.take(i as int), current@, sandbox, owner, metric, true),
        decreases previous.len() - i,
    ))]
    while i < previous.len() {
        let row = &previous[i];
        if replay_binding_relevant(&row.assignment.binding, sandbox, owner, metric) {
            let ranges = replay_physical_ranges(row, current);
            let covered = replay_covers(row.range, &ranges);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |point: int| row.range.from <= point < row.range.to implies
                    (#[trigger] replay_physical_point(row, current@, point)
                        == replay_ranges_contain(ranges@, ranges.len() as int, point)) by {}
                if covered {
                    assert forall |point: int| row.range.from <= point < row.range.to implies
                        #[trigger] replay_physical_point(row, current@, point) by {
                        assert(replay_ranges_contain(ranges@, ranges.len() as int, point));
                    }
                } else {
                    let missing = choose |point: int| row.range.from <= point < row.range.to
                        && !replay_ranges_contain(ranges@, ranges.len() as int, point);
                    assert(!replay_physical_point(row, current@, missing));
                }
                assert(replay_physical_row_covered(row, current@) == covered);
            }
            if !covered {
                return false;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(previous@.take(i as int + 1).drop_last() =~= previous@.take(i as int));
            assert(previous@.take(i as int + 1).last() == *row);
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(previous@.take(i as int) =~= previous@); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredSampleSpan<'a> {
    pub binding_id: &'a str,
    pub metric: usize,
    pub range: Range,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredRetainedSample<'a> {
    pub binding_id: &'a str,
    pub metric: usize,
    pub spans: Vec<Range>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures replay_sample_successor_rule(retained, current@, sample_id, accepted)
))]
pub fn replay_sample_successor(
    retained: &MeasuredPhysicalSupport<'_>,
    current: &[MeasuredPhysicalSupport<'_>],
    sample_id: &str,
) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= current.len(),
            !replay_has_sample_successor(retained, current@.take(i as int), sample_id),
        decreases current.len() - i,
    ))]
    while i < current.len() {
        let row = &current[i];
        if replay_support_successor(
            retained.original_id,
            &retained.assignment,
            row.original_id,
            &row.assignment,
            MeasuredReplayWitness::Observation(sample_id),
        ) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(replay_has_sample_successor(retained, current@, sample_id)) by {
                    assert(replay_support_successor_rule(retained.original_id, &retained.assignment,
                        current@[i as int].original_id, &current@[i as int].assignment,
                        MeasuredReplayWitness::Observation(sample_id), true));
                }
            }
            return true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(current@.take(i as int + 1).drop_last() =~= current@.take(i as int));
            assert(current@.take(i as int + 1).last() == *row);
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(current@.take(i as int) =~= current@); }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(ranges =>
    requires replay_sample_ordered(observations@)
    ensures replay_sample_ranges_rule(retained, current@, observations@, metric, ranges@)
))]
pub fn replay_sample_ranges(
    retained: &MeasuredPhysicalSupport<'_>,
    current: &[MeasuredPhysicalSupport<'_>],
    observations: &[MeasuredSampleSpan<'_>],
    metric: usize,
) -> Vec<Range> {
    let mut ranges = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= observations.len(),
            replay_sample_ordered(observations@),
            replay_sample_ranges_rule(retained, current@, observations@.take(i as int), metric, ranges@),
            i < observations.len() ==> forall |j: int| 0 <= j < ranges.len()
                ==> (#[trigger] ranges@[j]).from <= observations@[i as int].range.from,
        decreases observations.len() - i,
    ))]
    while i < observations.len() {
        let span = &observations[i];
        let matches =
            span.metric == metric && replay_sample_successor(retained, current, span.binding_id);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = ranges@; }
        if matches {
            ranges.push(span.range);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = observations@.take(i as int);
            let next = observations@.take(i as int + 1);
            assert(next =~= prefix.push(*span));
            assert forall |point: int|
                #[trigger] replay_ranges_contain(ranges@, ranges.len() as int, point)
                    == replay_sample_point(retained, current@, next, metric, point) by {
                let added = matches && replay_range_contains(span.range, point);
                assert(replay_sample_point(retained, current@, next, metric, point)
                    == (replay_sample_point(retained, current@, prefix, metric, point) || added)) by {
                    assert(matches == (span.metric == metric
                        && replay_has_sample_successor(retained, current@, span.binding_id)));
                    if replay_sample_point(retained, current@, next, metric, point) {
                        let j = choose |j: int| 0 <= j < next.len()
                            && (#[trigger] next[j]).metric == metric
                            && replay_range_contains(next[j].range, point)
                            && replay_has_sample_successor(retained, current@, next[j].binding_id);
                        if j < i {
                            assert(prefix[j] == next[j]);
                            assert(replay_sample_point(retained, current@, prefix, metric, point));
                        } else {
                            assert(j == i);
                            assert(next[j] == *span);
                        }
                    }
                    if replay_sample_point(retained, current@, prefix, metric, point) {
                        let j = choose |j: int| 0 <= j < prefix.len()
                            && (#[trigger] prefix[j]).metric == metric
                            && replay_range_contains(prefix[j].range, point)
                            && replay_has_sample_successor(retained, current@, prefix[j].binding_id);
                        assert(next[j] == prefix[j]);
                        assert(replay_sample_point(retained, current@, next, metric, point));
                    }
                    if added {
                        assert(next[i as int] == *span);
                        assert(replay_sample_point(retained, current@, next, metric, point));
                    }
                }
                if matches {
                    assert(ranges@ =~= before.push(span.range));
                    if replay_ranges_contain(ranges@, ranges.len() as int, point) {
                        let j = choose |j: int| 0 <= j < ranges.len()
                            && replay_range_contains(#[trigger] ranges@[j], point);
                        if j < before.len() {
                            assert(before[j] == ranges@[j]);
                            assert(replay_ranges_contain(before, before.len() as int, point));
                        } else {
                            assert(j == before.len());
                            assert(ranges@[j] == span.range);
                        }
                    }
                    if replay_ranges_contain(before, before.len() as int, point) {
                        let j = choose |j: int| 0 <= j < before.len()
                            && replay_range_contains(#[trigger] before[j], point);
                        assert(ranges@[j] == before[j]);
                        assert(replay_ranges_contain(ranges@, ranges.len() as int, point));
                    }
                    if added {
                        assert(ranges@[before.len() as int] == span.range);
                        assert(replay_ranges_contain(ranges@, ranges.len() as int, point));
                    }
                }
            }
            assert(replay_ranges_ordered(ranges@));
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(observations@.take(i as int) =~= observations@); }
    ranges
}

#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires replay_sample_ordered(observations@)
    ensures replay_observation_covered_rule(retained, old, current@, observations@, covered)
))]
pub fn replay_observation_covered(
    retained: &MeasuredPhysicalSupport<'_>,
    old: &MeasuredRetainedSample<'_>,
    current: &[MeasuredPhysicalSupport<'_>],
    observations: &[MeasuredSampleSpan<'_>],
) -> bool {
    let ranges = replay_sample_ranges(retained, current, observations, old.metric);
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= old.spans.len(),
            replay_sample_ranges_rule(retained, current@, observations@, old.metric, ranges@),
            forall |j: int| 0 <= j < i
                ==> replay_sample_span_covered(retained, #[trigger] old.spans@[j], current@, observations@, old.metric),
        decreases old.spans.len() - i,
    ))]
    while i < old.spans.len() {
        let span = old.spans[i];
        let covered = replay_covers(span, &ranges);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            if covered {
                assert forall |point: int| span.from <= point < span.to implies
                    #[trigger] replay_sample_point(retained, current@, observations@, old.metric, point) by {
                    assert(replay_ranges_contain(ranges@, ranges.len() as int, point));
                }
            } else {
                let missing = choose |point: int| span.from <= point < span.to
                    && !replay_ranges_contain(ranges@, ranges.len() as int, point);
                assert(!replay_sample_point(retained, current@, observations@, old.metric, missing));
            }
            assert(replay_sample_span_covered(retained, span, current@, observations@, old.metric) == covered);
        }
        if !covered {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    requires replay_sample_ordered(observations@)
    ensures replay_retains_samples_rule(previous@, old@, current@, observations@, metric, retained)
))]
pub fn replay_retains_samples(
    previous: &[MeasuredReplaySegment<'_, MeasuredPhysicalSupport<'_>>],
    old: &[MeasuredRetainedSample<'_>],
    current: &[MeasuredPhysicalSupport<'_>],
    observations: &[MeasuredSampleSpan<'_>],
    metric: usize,
) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= old.len(),
            replay_sample_ordered(observations@),
            replay_retains_samples_rule(previous@, old@.take(i as int), current@, observations@, metric, true),
        decreases old.len() - i,
    ))]
    while i < old.len() {
        let sample = &old[i];
        if sample.metric == metric {
            let retained = replay_first_segment(previous, sample.binding_id);
            let covered = match retained {
                Some(row) => replay_observation_covered(row, sample, current, observations),
                None => false,
            };
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn unique_segment<T>(
                    rows: Seq<MeasuredReplaySegment<'_, T>>, id: &str,
                    first: Option<&T>, second: &T,
                )
                    requires replay_first_segment_rule(rows, id, first),
                        replay_first_segment_rule(rows, id, Some(second)),
                    ensures first == Some(second),
                {
                    let j = choose |j: int| 0 <= j < rows.len()
                        && (#[trigger] rows[j]).id@ == id@ && second == &rows[j].value
                        && forall |n: int| 0 <= n < j ==> (#[trigger] rows[n]).id@ != id@;
                    match first {
                        None => { assert(rows[j].id@ != id@); }
                        Some(row) => {
                            let i = choose |i: int| 0 <= i < rows.len()
                                && (#[trigger] rows[i]).id@ == id@ && row == &rows[i].value
                                && forall |n: int| 0 <= n < i ==> (#[trigger] rows[n]).id@ != id@;
                            if i < j {
                                assert(rows[i].id@ != id@);
                            } else if j < i {
                                assert(rows[j].id@ != id@);
                            }
                            assert(i == j);
                        }
                    }
                }
                if covered {
                    let row = retained.unwrap();
                    assert(replay_sample_preserved(previous@, sample, current@, observations@)) by {
                        assert(replay_sample_row_covered(row, sample, current@, observations@));
                    }
                } else {
                    assert(!replay_sample_preserved(previous@, sample, current@, observations@)) by {
                        if replay_sample_preserved(previous@, sample, current@, observations@) {
                            let other = choose |row: &MeasuredPhysicalSupport<'_>|
                                replay_first_segment_rule(previous@, sample.binding_id, Some(row))
                                && replay_sample_row_covered(row, sample, current@, observations@);
                            unique_segment(previous@, sample.binding_id, retained, other);
                            assert(!replay_sample_row_covered(other, sample, current@, observations@));
                        }
                    }
                }
            }
            if !covered {
                return false;
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(old@.take(i as int + 1).drop_last() =~= old@.take(i as int));
            assert(old@.take(i as int + 1).last() == *sample);
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(old@.take(i as int) =~= old@); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredReplayMetricInput<'a> {
    pub coverage: &'a [u8],
    pub quantity: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MeasuredReplayMetricFailure {
    Corrupt(usize),
    EvidenceLoss(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_replay_probe_rule(previous, current, result)
))]
pub fn measured_replay_probe(
    previous: &MeasuredReplayMetricInput<'_>,
    current: &MeasuredReplayMetricInput<'_>,
) -> Option<MeasuredRefreshMetric> {
    let previous_coverage = measured_replay_decimal(previous.coverage)?;
    let current_coverage = measured_replay_decimal(current.coverage)?;
    Some(measured_refresh_metric(
        previous_coverage,
        current_coverage,
        previous.quantity,
        current.quantity,
    ))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |i: usize| i < 3 ==> support.requires((i,)),
        forall |i: usize| i < 3 ==> revokes.requires((i,)),
    ensures measured_replay_metrics_rule(previous@, current@, support, revokes, result)
))]
pub fn measured_replay_metrics<Support: Fn(usize) -> bool, Revokes: Fn(usize) -> bool>(
    previous: &[MeasuredReplayMetricInput<'_>; 3],
    current: &[MeasuredReplayMetricInput<'_>; 3],
    support: Support,
    revokes: Revokes,
) -> Result<(), MeasuredReplayMetricFailure> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= 3,
            previous@.len() == 3,
            current@.len() == 3,
            forall |j: usize| j < 3 ==> support.requires((j,)),
            forall |j: usize| j < 3 ==> revokes.requires((j,)),
            i > 0 ==> measured_replay_metric_passes(&previous@[0], &current@[0], 0, support, revokes),
            i > 1 ==> measured_replay_metric_passes(&previous@[1], &current@[1], 1, support, revokes),
            i > 2 ==> measured_replay_metric_passes(&previous@[2], &current@[2], 2, support, revokes),
        decreases 3 - i,
    ))]
    while i < 3 {
        let Some(probe) = measured_replay_probe(&previous[i], &current[i]) else {
            return Err(MeasuredReplayMetricFailure::Corrupt(i));
        };
        let retained = match probe {
            MeasuredRefreshMetric::Retained => true,
            MeasuredRefreshMetric::CheckSupport => support(i),
            MeasuredRefreshMetric::RequireInvalidation => false,
        };
        if !retained && !revokes(i) {
            return Err(MeasuredReplayMetricFailure::EvidenceLoss(i));
        }
        i += 1;
    }
    Ok(())
}
