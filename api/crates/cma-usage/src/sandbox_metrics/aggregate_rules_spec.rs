verus! {

pub open spec fn earlier(left: u64, right: u64) -> int {
    if left <= right { left as int } else { right as int }
}

pub open spec fn later(left: u64, right: u64) -> int {
    if left >= right { left as int } else { right as int }
}

pub open spec fn binding_bounds_rule(
    from: u64, until: Option<u64>, observed: u64, cutoff: u64, result: Range,
) -> bool {
    let source_end = match until { Some(end) => end, None => observed };
    &&& result.from == from
    &&& result.to >= from
    &&& if source_end <= from || cutoff <= from {
        result.to == from
    } else {
        result.to as int == earlier(source_end, cutoff)
    }
}

pub open spec fn binding_eligible(binding: &BindingIdentity<'_>, window: Range) -> bool {
    binding.verified && later(binding.proof_range.from, window.from) < earlier(binding.proof_range.to, window.to)
}

pub open spec fn binding_conflict(
    binding: &BindingIdentity<'_>, start: int, end: int, other: &BindingIdentity<'_>,
) -> bool {
    &&& other.id@ != binding.id@
    &&& other.physical_key@ == binding.physical_key@
    &&& start < other.proof_range.to
    &&& other.proof_range.from < end
    &&& other.proof_range.from < other.proof_range.to
}

pub open spec fn binding_resolution_rule(
    binding: &BindingIdentity<'_>, candidates: Seq<BindingIdentity<'_>>,
    window: Range, prior: Seq<&String>, after: Seq<&String>, result: BindingDecision,
) -> bool {
    let start = later(binding.proof_range.from, window.from);
    let end = earlier(binding.proof_range.to, window.to);
    let conflict = exists |i: int| 0 <= i < candidates.len()
        && binding_conflict(binding, start, end, #[trigger] &candidates[i]);
    let seen = exists |i: int| 0 <= i < prior.len() && (#[trigger] prior[i])@ == binding.id@;
    match result {
        BindingDecision::Skip => after == prior && (!binding_eligible(binding, window) || (seen && !conflict)),
        BindingDecision::Conflict => after == prior && binding_eligible(binding, window) && conflict,
        BindingDecision::Include(support) =>
            binding_eligible(binding, window) && !conflict && !seen
                && support.from == start && support.to == end && after == prior.push(binding.id),
    }
}

pub open spec fn series_plan_rule(
    home: bool, volume: &String, pod: Option<&String>, cluster: &String, namespace: &String,
    result: SeriesPlan<'_>,
) -> bool {
    &&& result.primary.identity.cluster == Some(cluster) && result.primary.identity.namespace == Some(namespace)
    &&& result.capacity.role == SeriesRole::VolumeCapacity && result.capacity.name == Some(volume)
    &&& result.capacity.cluster == Some(cluster) && result.capacity.namespace == Some(namespace)
    &&& if home {
        result.primary.identity.role == SeriesRole::VolumeUsed && result.primary.identity.name == Some(volume)
            && result.primary.mode == IntegrationMode::Gauge && result.second.is_none()
    } else {
        result.primary.identity.role == SeriesRole::CpuCounter && result.primary.identity.name == pod
            && result.primary.mode == IntegrationMode::Counter
            && result.second is Some
            && result.second.unwrap().identity.role == SeriesRole::WorkingSet
            && result.second.unwrap().identity.name == pod
            && result.second.unwrap().identity.cluster == Some(cluster)
            && result.second.unwrap().identity.namespace == Some(namespace)
            && result.second.unwrap().mode == IntegrationMode::Gauge
    }
}

pub open spec fn same_present_text(left: Option<&String>, right: Option<&String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        _ => false,
    }
}

pub open spec fn series_matches(expected: SeriesIdentity<'_>, candidate: SeriesIdentity<'_>) -> bool {
    &&& candidate.role == expected.role
    &&& same_present_text(candidate.name, expected.name)
    &&& same_present_text(candidate.cluster, expected.cluster)
    &&& same_present_text(candidate.namespace, expected.namespace)
}

pub open spec fn series_selection_rule(
    expected: SeriesIdentity<'_>, candidates: Seq<SeriesIdentity<'_>>, result: SeriesSelection,
) -> bool {
    match result {
        SeriesSelection::Missing =>
            forall |i: int| 0 <= i < candidates.len() ==> !series_matches(expected, #[trigger] candidates[i]),
        SeriesSelection::Unique(index) =>
            0 <= index < candidates.len() && series_matches(expected, candidates[index as int])
            && forall |i: int| 0 <= i < candidates.len() && i != index
                ==> !series_matches(expected, #[trigger] candidates[i]),
        SeriesSelection::Ambiguous =>
            exists |i: int, j: int| 0 <= i < j < candidates.len()
                && series_matches(expected, #[trigger] candidates[i])
                && series_matches(expected, #[trigger] candidates[j]),
    }
}

}
