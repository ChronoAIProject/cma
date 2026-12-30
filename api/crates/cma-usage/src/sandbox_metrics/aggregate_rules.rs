//! Binding and series decisions made before integrating observations.

use crate::range::Range;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("aggregate_rules_spec.rs");

/// Clip the proof interval using the observation time for an open binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures binding_bounds_rule(from, until, observed, cutoff, result)
))]
pub fn binding_bounds(from: u64, until: Option<u64>, observed: u64, cutoff: u64) -> Range {
    Range {
        from,
        to: until.unwrap_or(observed).min(cutoff).max(from),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingIdentity<'a> {
    pub id: &'a String,
    pub physical_key: String,
    pub proof_range: Range,
    pub verified: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingDecision {
    Skip,
    Conflict,
    Include(Range),
}

/// Resolve one binding, rejecting cross-ID overlap before reusing an ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures binding_resolution_rule(binding, candidates@, window, old(seen)@, final(seen)@, result)
))]
pub fn binding_resolution<'a>(
    binding: &BindingIdentity<'a>,
    candidates: &[BindingIdentity<'_>],
    window: Range,
    seen: &mut Vec<&'a String>,
) -> BindingDecision {
    if !binding.verified {
        return BindingDecision::Skip;
    }
    let support = binding.proof_range.intersect(window);
    if support.seconds() == 0 {
        return BindingDecision::Skip;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= candidates.len(),
            seen@ == old(seen)@,
            binding_eligible(binding, window),
            support.from as int == later(binding.proof_range.from, window.from),
            support.to as int == earlier(binding.proof_range.to, window.to),
            forall |j: int| 0 <= j < i ==> !binding_conflict(binding, support.from as int, support.to as int, #[trigger] &candidates@[j]),
        decreases candidates.len() - i
    ))]
    while i < candidates.len() {
        let other = &candidates[i];
        if *other.id != *binding.id
            && other.physical_key == binding.physical_key
            && other.proof_range.intersect(support).seconds() > 0
        {
            return BindingDecision::Conflict;
        }
        i += 1;
    }

    let mut j = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            j <= seen.len(),
            seen@ == old(seen)@,
            binding_eligible(binding, window),
            support.from as int == later(binding.proof_range.from, window.from),
            support.to as int == earlier(binding.proof_range.to, window.to),
            forall |k: int| 0 <= k < candidates.len() ==> !binding_conflict(binding, support.from as int, support.to as int, #[trigger] &candidates@[k]),
            forall |k: int| 0 <= k < j ==> (#[trigger] seen@[k])@ != binding.id@,
        decreases seen.len() - j
    ))]
    while j < seen.len() {
        if *seen[j] == *binding.id {
            return BindingDecision::Skip;
        }
        j += 1;
    }
    seen.push(binding.id);
    BindingDecision::Include(support)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SeriesRole {
    CpuCounter,
    WorkingSet,
    VolumeUsed,
    VolumeCapacity,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SeriesIdentity<'a> {
    pub role: SeriesRole,
    pub name: Option<&'a String>,
    pub cluster: Option<&'a String>,
    pub namespace: Option<&'a String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum IntegrationMode {
    Counter,
    Gauge,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PrimarySeries<'a> {
    pub identity: SeriesIdentity<'a>,
    pub mode: IntegrationMode,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SeriesPlan<'a> {
    pub primary: PrimarySeries<'a>,
    pub second: Option<PrimarySeries<'a>>,
    pub capacity: SeriesIdentity<'a>,
}

/// Assign the exact names and resource order for the selected binding kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures series_plan_rule(home, volume, pod, cluster, namespace, result)
))]
pub fn series_plan<'a>(
    home: bool,
    volume: &'a String,
    pod: Option<&'a String>,
    cluster: &'a String,
    namespace: &'a String,
) -> SeriesPlan<'a> {
    let capacity = SeriesIdentity {
        role: SeriesRole::VolumeCapacity,
        name: Some(volume),
        cluster: Some(cluster),
        namespace: Some(namespace),
    };
    if home {
        SeriesPlan {
            primary: PrimarySeries {
                identity: SeriesIdentity {
                    role: SeriesRole::VolumeUsed,
                    ..capacity
                },
                mode: IntegrationMode::Gauge,
            },
            second: None,
            capacity,
        }
    } else {
        let primary = SeriesIdentity {
            role: SeriesRole::CpuCounter,
            name: pod,
            ..capacity
        };
        SeriesPlan {
            primary: PrimarySeries {
                identity: primary,
                mode: IntegrationMode::Counter,
            },
            second: Some(PrimarySeries {
                identity: SeriesIdentity {
                    role: SeriesRole::WorkingSet,
                    ..primary
                },
                mode: IntegrationMode::Gauge,
            }),
            capacity,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SeriesSelection {
    Missing,
    Unique(usize),
    Ambiguous,
}

/// Return a match only when its role, name, cluster and namespace are unique.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures series_selection_rule(expected, candidates@, result)
))]
pub fn series_selection(
    expected: SeriesIdentity<'_>,
    candidates: &[SeriesIdentity<'_>],
) -> SeriesSelection {
    let (Some(name), Some(cluster), Some(namespace)) =
        (expected.name, expected.cluster, expected.namespace)
    else {
        return SeriesSelection::Missing;
    };
    let mut found = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= candidates.len(),
            expected.name == Some(name), expected.cluster == Some(cluster), expected.namespace == Some(namespace),
            found.is_some() ==> 0 <= found.unwrap() < i && series_matches(expected, candidates@[found.unwrap() as int]),
            forall |j: int| 0 <= j < i && series_matches(expected, #[trigger] candidates@[j]) ==> found == Some(j as usize),
        decreases candidates.len() - i
    ))]
    while i < candidates.len() {
        let candidate = candidates[i];
        let same_role = matches!(
            (candidate.role, expected.role),
            (SeriesRole::CpuCounter, SeriesRole::CpuCounter)
                | (SeriesRole::WorkingSet, SeriesRole::WorkingSet)
                | (SeriesRole::VolumeUsed, SeriesRole::VolumeUsed)
                | (SeriesRole::VolumeCapacity, SeriesRole::VolumeCapacity)
        );
        let matched =
            if let (Some(candidate_name), Some(candidate_cluster), Some(candidate_namespace)) =
                (candidate.name, candidate.cluster, candidate.namespace)
            {
                same_role
                    && *candidate_name == *name
                    && *candidate_cluster == *cluster
                    && *candidate_namespace == *namespace
            } else {
                false
            };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(candidate == candidates@[i as int]);
            assert(same_role == (candidate.role == expected.role));
            assert(matched == series_matches(expected, candidate));
        }
        if matched {
            if let Some(_previous) = found {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(0 <= _previous < i);
                    assert(series_matches(expected, candidates@[_previous as int]));
                }
                return SeriesSelection::Ambiguous;
            }
            found = Some(i);
        }
        i += 1;
    }
    match found {
        Some(index) => SeriesSelection::Unique(index),
        None => SeriesSelection::Missing,
    }
}
