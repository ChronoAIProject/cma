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
