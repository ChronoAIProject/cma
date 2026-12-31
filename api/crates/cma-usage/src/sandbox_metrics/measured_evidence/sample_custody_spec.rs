verus! {

pub open spec fn physical_binding_rule(
    binding: &BindingSource<'_>, mapping: u64, metric: MetricKind,
    result: Result<PhysicalPlan<'_>, EvidenceError>,
) -> bool {
    let verified = mapping > 0 && binding.schema == 1 && binding.revision > 0
        && binding.proof_version > 0 && binding.proof is Verified
        && binding.id@.len() > 0 && binding.owner@.len() > 0 && binding.sandbox@.len() > 0
        && binding.cluster@.len() > 0 && binding.namespace@.len() > 0;
    let volume = metric is VolumeUsed || metric is VolumeCapacity;
    let native_compute = binding.runtime_generation matches Some(generation) && generation > 0;
    let named_compute = binding.pod_uid matches Some(pod) && pod@.len() > 0
        && (binding.container_id matches Some(container) && container@.len() > 0);
    let compute = verified && binding.lane is Compute && !volume && native_compute && named_compute;
    let home = verified && binding.lane is Home && volume && binding.volume_uid@.len() > 0;
    match result {
        Ok(PhysicalPlan::Compute { pod_uid, container_id }) => compute
            && (binding.pod_uid matches Some(pod) && pod@ == pod_uid@)
            && (binding.container_id matches Some(container) && container@ == container_id@),
        Ok(PhysicalPlan::Home { volume_uid }) => home && binding.volume_uid@ == volume_uid@,
        Err(error) => error == EvidenceError::Attribution && !compute && !home,
    }
}

pub open spec fn matching_label(actual: Option<&str>, expected: &str) -> bool {
    actual matches Some(actual) && actual@ == expected@
}

pub open spec fn label_matches_rule(actual: Option<&str>, expected: &str, equal: bool) -> bool {
    equal <==> matching_label(actual, expected)
}

pub open spec fn labels_rule(
    identity: PhysicalPlan<'_>,
    binding_name: (Option<&str>, &str),
    cluster: &str,
    namespace: &str,
    received_name: &str,
    received: RawLabels<'_>,
    equal: bool,
) -> bool {
    let common = matching_label(received.cluster, cluster) && matching_label(received.namespace, namespace);
    let physical = match identity {
        PhysicalPlan::Compute { pod_uid, container_id } => matching_label(binding_name.0, received_name)
            && matching_label(received.pod_uid, pod_uid) && matching_label(received.container_id, container_id),
        PhysicalPlan::Home { volume_uid } => received_name@ == binding_name.1@
            && matching_label(received.volume_uid, volume_uid),
    };
    equal <==> common && physical
}


pub open spec fn same_lineage(left: Lineage<'_>, right: Lineage<'_>) -> bool {
    (left.generation, left.sandbox_uid@, left.claim_uid@) == (right.generation, right.sandbox_uid@, right.claim_uid@)
}

pub open spec fn lineage_rule(metric: MetricKind, original: Lineage<'_>, result: Option<Lineage<'_>>) -> bool {
    let volume = metric is VolumeUsed || metric is VolumeCapacity;
    match result {
        None => volume,
        Some(result) => !volume && same_lineage(original, result),
    }
}

pub open spec fn attribution_replay_rule(
    previous: &ReplayAttribution<'_>, incoming: &ReplayAttribution<'_>, result: Result<(), EvidenceError>,
) -> bool {
    let same_capture = (previous.id@, previous.value@, previous.owner@, previous.sandbox@)
        == (incoming.id@, incoming.value@, incoming.owner@, incoming.sandbox@);
    let same_binding = match (previous.lineage, incoming.lineage) {
        (None, None) => true,
        (Some(previous), Some(incoming)) => same_lineage(previous, incoming),
        _ => false,
    };
    result == if same_capture && same_binding { Ok(()) } else { Err(EvidenceError::ConflictingObservation) }
}

pub open spec fn series_scope_rule(left: &SeriesScope<'_>, right: &SeriesScope<'_>, equal: bool) -> bool {
    equal <==> (left.source@, left.metric, left.cluster@, left.namespace@)
        == (right.source@, right.metric, right.cluster@, right.namespace@)
}

pub open spec fn physical_scope_rule(left: PhysicalPlan<'_>, right: PhysicalPlan<'_>, equal: bool) -> bool {
    equal <==> match (left, right) {
        (PhysicalPlan::Compute { pod_uid, container_id }, PhysicalPlan::Compute {
            pod_uid: other_pod, container_id: other_container,
        }) => (pod_uid@, container_id@) == (other_pod@, other_container@),
        (PhysicalPlan::Home { volume_uid }, PhysicalPlan::Home { volume_uid: other }) => volume_uid@ == other@,
        _ => false,
    }
}

pub open spec fn capture_bounds_rule(request: Range, result: Result<(), EvidenceError>) -> bool {
    result == if 0 < request.to as int - request.from <= 86_400 { Ok(()) } else { Err(EvidenceError::InvalidSample) }
}

pub open spec fn milliseconds_rule(range: Range, result: Result<(u64, u64), EvidenceError>) -> bool {
    let from = range.from as int * 1000;
    let to = range.to as int * 1000;
    match result {
        Ok((a, b)) => (a as int, b as int) == (from, to),
        Err(error) => error == EvidenceError::InvalidSample && (from > u64::MAX || to > u64::MAX),
    }
}


pub open spec fn retained_observation_header_rule(
    version: u32, source: &str, expected_source: &str, stored_id: &str, lookup_id: &str,
    projected_id: &str, result: Result<(), EvidenceError>,
) -> bool {
    let exact = version == 1 && source@ == expected_source@
        && (stored_id@, projected_id@) == (lookup_id@, lookup_id@);
    result == if exact { Ok(()) } else { Err(EvidenceError::InvalidSample) }
}

pub open spec fn retained_sample_scope_rule(
    digest: &str, requested: &str, timestamp_ms: u64, scope: Range, bits: u64,
    result: Result<(), EvidenceError>,
) -> bool {
    let present = scope.from as int <= timestamp_ms as int / 1000 < scope.to as int;
    let amount = crate::allocation_bucket_publication::finite_nonnegative_amount_rule(bits, true);
    result == if present && amount && digest@ == requested@ { Ok(()) } else { Err(EvidenceError::InvalidSample) }
}

pub open spec fn capture_sample_rule(scope: (u64, u64), timestamp_ms: u64, bits: u64, result: CapturedSample) -> bool {
    let window = scope.0 <= timestamp_ms < scope.1;
    let valid = crate::allocation_bucket_publication::finite_nonnegative_amount_rule(bits, true);
    match result {
        CapturedSample::Skip => !window,
        CapturedSample::Refuse => window && !valid,
        CapturedSample::Insert => window && valid,
    }
}

pub open spec fn captured_duplicate_rule(
    previous: Option<[u8; 8]>, incoming: &[u8; 8], result: Result<(), EvidenceError>,
) -> bool {
    let conflicts = previous matches Some(previous) && !(previous@ =~= incoming@);
    result == if conflicts { Err(EvidenceError::ConflictingObservation) } else { Ok(()) }
}


pub open spec fn sample_key_fields_rule(
    source: &str, cluster: &str, namespace: &str, timestamp: u64,
    key: (&str, &str, &str, u64),
) -> bool {
    (key.0@, key.1@, key.2@, key.3) == (source@, cluster@, namespace@, timestamp)
}

}
