use super::measured_batch_scope::{matching_metric, volume_metric, MetricKind};
use super::EvidenceError;
use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sample_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingLane {
    Compute,
    Home,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingProof {
    Verified,
    Unattributed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingSource<'a> {
    pub id: &'a str,
    pub schema: u32,
    pub revision: u64,
    pub proof_version: u32,
    pub proof: BindingProof,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub cluster: &'a str,
    pub namespace: &'a str,
    pub lane: BindingLane,
    pub runtime_generation: Option<u64>,
    pub pod_uid: Option<&'a str>,
    pub container_id: Option<&'a str>,
    pub volume_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PhysicalPlan<'a> {
    Compute {
        pod_uid: &'a str,
        container_id: &'a str,
    },
    Home {
        volume_uid: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures physical_binding_rule(binding, mapping, metric, result),
))]
pub fn prepare_physical_identity<'a>(
    binding: &BindingSource<'a>,
    mapping: u64,
    metric: MetricKind,
) -> Result<PhysicalPlan<'a>, EvidenceError> {
    if binding.schema != 1
        || mapping == 0
        || binding.revision == 0
        || binding.proof_version == 0
        || !matches!(binding.proof, BindingProof::Verified)
        || binding.id.is_empty()
        || binding.owner.is_empty()
        || binding.sandbox.is_empty()
        || binding.cluster.is_empty()
        || binding.namespace.is_empty()
    {
        return Err(EvidenceError::Attribution);
    }
    match (binding.lane, metric) {
        (BindingLane::Compute, MetricKind::Cpu | MetricKind::Memory) => {
            match (
                binding.runtime_generation,
                binding.pod_uid,
                binding.container_id,
            ) {
                (Some(generation), Some(pod_uid), Some(container_id))
                    if generation > 0 && !pod_uid.is_empty() && !container_id.is_empty() =>
                {
                    Ok(PhysicalPlan::Compute {
                        pod_uid,
                        container_id,
                    })
                }
                _ => Err(EvidenceError::Attribution),
            }
        }
        (BindingLane::Home, MetricKind::VolumeUsed | MetricKind::VolumeCapacity) => {
            if binding.volume_uid.is_empty() {
                Err(EvidenceError::Attribution)
            } else {
                Ok(PhysicalPlan::Home {
                    volume_uid: binding.volume_uid,
                })
            }
        }
        _ => Err(EvidenceError::Attribution),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RawLabels<'a> {
    pub cluster: Option<&'a str>,
    pub namespace: Option<&'a str>,
    pub pod_uid: Option<&'a str>,
    pub container_id: Option<&'a str>,
    pub volume_uid: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures labels_rule(identity, binding_name, cluster, namespace, received_name, received, equal),
))]
pub fn raw_labels_match(
    identity: PhysicalPlan<'_>,
    binding_name: (Option<&str>, &str),
    cluster: &str,
    namespace: &str,
    received_name: &str,
    received: RawLabels<'_>,
) -> bool {
    if !label_is(received.cluster, cluster) || !label_is(received.namespace, namespace) {
        return false;
    }
    match identity {
        PhysicalPlan::Compute {
            pod_uid,
            container_id,
        } => {
            label_is(binding_name.0, received_name)
                && label_is(received.pod_uid, pod_uid)
                && label_is(received.container_id, container_id)
        }
        PhysicalPlan::Home { volume_uid } => {
            binding_name.1 == received_name && label_is(received.volume_uid, volume_uid)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures label_matches_rule(actual, expected, equal)))]
pub fn label_is(actual: Option<&str>, expected: &str) -> bool {
    match actual {
        Some(actual) => actual == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Lineage<'a> {
    pub generation: Option<u64>,
    pub sandbox_uid: &'a str,
    pub claim_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_rule(metric, original, result)))]
pub fn attribution_lineage(metric: MetricKind, original: Lineage<'_>) -> Option<Lineage<'_>> {
    if volume_metric(metric) {
        None
    } else {
        Some(original)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayAttribution<'a> {
    pub id: &'a str,
    pub value: &'a [u8; 8],
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub lineage: Option<Lineage<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures attribution_replay_rule(previous, incoming, result),
))]
pub fn verify_attribution_replay(
    previous: &ReplayAttribution<'_>,
    incoming: &ReplayAttribution<'_>,
) -> Result<(), EvidenceError> {
    if previous.id != incoming.id
        || previous.owner != incoming.owner
        || previous.sandbox != incoming.sandbox
        || !super::measured_batch_scope::same_bytes(
            previous.value.as_slice(),
            incoming.value.as_slice(),
        )
    {
        return Err(EvidenceError::ConflictingObservation);
    }
    match (previous.lineage, incoming.lineage) {
        (None, None) => Ok(()),
        (Some(previous), Some(incoming))
            if previous.generation == incoming.generation
                && previous.sandbox_uid == incoming.sandbox_uid
                && previous.claim_uid == incoming.claim_uid =>
        {
            Ok(())
        }
        _ => Err(EvidenceError::ConflictingObservation),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SeriesScope<'a> {
    pub source: &'a str,
    pub metric: MetricKind,
    pub cluster: &'a str,
    pub namespace: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures series_scope_rule(left, right, equal)))]
pub fn same_series_scope(left: &SeriesScope<'_>, right: &SeriesScope<'_>) -> bool {
    left.source == right.source
        && matching_metric(left.metric, right.metric)
        && left.cluster == right.cluster
        && left.namespace == right.namespace
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures physical_scope_rule(left, right, equal)))]
pub fn same_physical_identity(left: PhysicalPlan<'_>, right: PhysicalPlan<'_>) -> bool {
    match (left, right) {
        (
            PhysicalPlan::Compute {
                pod_uid,
                container_id,
            },
            PhysicalPlan::Compute {
                pod_uid: other_pod,
                container_id: other_container,
            },
        ) => pod_uid == other_pod && container_id == other_container,
        (PhysicalPlan::Home { volume_uid }, PhysicalPlan::Home { volume_uid: other }) => {
            volume_uid == other
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_bounds_rule(request, result)))]
pub fn checked_capture_bounds(request: Range) -> Result<(), EvidenceError> {
    if request.from >= request.to || request.seconds() > 86_400 {
        return Err(EvidenceError::InvalidSample);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures milliseconds_rule(range, result)))]
pub fn capture_millisecond_bounds(range: Range) -> Result<(u64, u64), EvidenceError> {
    let from = range
        .from
        .checked_mul(1000)
        .ok_or(EvidenceError::InvalidSample)?;
    let to = range
        .to
        .checked_mul(1000)
        .ok_or(EvidenceError::InvalidSample)?;
    Ok((from, to))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_observation_header_rule(
        version, source, expected_source, stored_id, lookup_id, projected_id, result,
    ),
))]
pub fn retained_observation_header(
    version: u32,
    source: &str,
    expected_source: &str,
    stored_id: &str,
    lookup_id: &str,
    projected_id: &str,
) -> Result<(), EvidenceError> {
    if version != 1
        || source != expected_source
        || stored_id != lookup_id
        || projected_id != lookup_id
    {
        return Err(EvidenceError::InvalidSample);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_sample_scope_rule(digest, requested, timestamp_ms, scope, bits, result),
))]
pub fn retained_sample_scope(
    digest: &str,
    requested: &str,
    timestamp_ms: u64,
    scope: Range,
    bits: u64,
) -> Result<(), EvidenceError> {
    let second = timestamp_ms / 1000;
    if digest != requested
        || second < scope.from
        || second >= scope.to
        || !crate::allocation_bucket_publication::finite_nonnegative_amount(bits)
    {
        return Err(EvidenceError::InvalidSample);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapturedSample {
    Skip,
    Refuse,
    Insert,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_sample_rule(scope, timestamp_ms, bits, result),
))]
pub fn capture_sample(scope: (u64, u64), timestamp_ms: u64, bits: u64) -> CapturedSample {
    if timestamp_ms < scope.0 || timestamp_ms >= scope.1 {
        CapturedSample::Skip
    } else if !crate::allocation_bucket_publication::finite_nonnegative_amount(bits) {
        CapturedSample::Refuse
    } else {
        CapturedSample::Insert
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures captured_duplicate_rule(previous, incoming, result),
))]
pub fn admit_captured_duplicate(
    previous: Option<[u8; 8]>,
    incoming: &[u8; 8],
) -> Result<(), EvidenceError> {
    if let Some(previous) = previous {
        if !super::measured_batch_scope::same_bytes(previous.as_slice(), incoming.as_slice()) {
            return Err(EvidenceError::ConflictingObservation);
        }
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures sample_key_fields_rule(source, cluster, namespace, timestamp, key)
))]
pub fn sample_key_fields<'a>(
    source: &'a str,
    cluster: &'a str,
    namespace: &'a str,
    timestamp: u64,
) -> (&'a str, &'a str, &'a str, u64) {
    (source, cluster, namespace, timestamp)
}
