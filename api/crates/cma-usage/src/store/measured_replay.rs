//! Read retained measured evidence on the publisher's snapshot.
use crate::{
    allocated_project::{ProjectionTransaction, EVIDENCE},
    allocated_stream_records::{hash, ResourceSnapshot},
    completeness_publication_rules::{completeness_retained_digest, CompletenessBindings},
    measured_completeness_rules::{MeasuredManifestScope, MeasuredRebuildScope},
    measured_export_records::{FactHead, MeasuredStream},
    measured_freeze::MeasuredManifest,
    measured_replay_rules::{
        measured_bindings_invalidated, measured_replay_scope, replay_retains_physical,
        replay_retains_samples, replay_sample_key, MeasuredPhysicalSupport,
        MeasuredReplayAssignment, MeasuredReplayBinding, MeasuredReplayManifest,
        MeasuredReplaySegment, MeasuredReplayTarget, MeasuredRetainedSample, MeasuredSampleSpan,
    },
    sandbox_metrics::{Binding, BindingKind, ProofStatus, Range},
    sandbox_usage_evidence::{MeasuredMinute, ObservedSupport},
};
use mongodb::{bson::doc, ClientSession};
use serde::de::DeserializeOwned;

#[derive(Clone, Debug)]
pub struct PreviousMeasuredEvidence {
    pub fact: MeasuredMinute,
    pub bindings: Vec<Binding>,
    pub support: Vec<(String, Binding)>,
    pub observations: Vec<ObservedSupport>,
}

pub struct MeasuredReplayInput<'a> {
    pub minute: u64,
    pub stream: &'a MeasuredStream,
    pub resource: &'a ResourceSnapshot,
    pub bindings: &'a [Binding],
}

#[derive(Debug)]
pub enum MeasuredReplayReadError {
    Driver(mongodb::error::Error),
    Corrupt,
}

// formal: no decision — Borrow the original runtime and Home resource identity.
fn resource_bindings(resource: &ResourceSnapshot) -> CompletenessBindings<'_> {
    CompletenessBindings {
        compute: resource.runtime_id.as_deref(),
        compute_generation: resource.runtime_generation,
        home: resource.home_id.as_deref(),
        home_generation: resource.home_generation.as_deref(),
    }
}

// formal: core — Read the same evidence key and validate its exact typed manifest on the caller's session. | measured_replay_rules::measured_replay_scope
pub async fn read_previous_measured_evidence<Input: DeserializeOwned>(
    io: &impl ProjectionTransaction,
    session: &mut ClientSession,
    stream: &MeasuredStream,
    minute: u64,
    head: &FactHead<ResourceSnapshot>,
    fields: impl for<'a> FnOnce(&'a Input) -> MeasuredReplayInput<'a>,
    binding_segments: impl FnOnce(&Input) -> Vec<(String, Binding)>,
) -> Result<PreviousMeasuredEvidence, MeasuredReplayReadError> {
    let row = io
        .collection(EVIDENCE)
        .find_one(doc! {"_id":format!("measured:{}:{}",stream.id,head.evidence_id)})
        .session(session)
        .await
        .map_err(MeasuredReplayReadError::Driver)?
        .ok_or(MeasuredReplayReadError::Corrupt)?;
    let bytes = row
        .get_binary_generic("manifest")
        .map_err(|_| MeasuredReplayReadError::Corrupt)?;
    decode_previous_measured_evidence(bytes, stream, minute, head, fields, binding_segments)
}

// formal: core — Pass the actual retained manifest, frozen bucket and head identities to the replay scope rule. | measured_replay_rules::measured_replay_scope
pub fn decode_previous_measured_evidence<Input: DeserializeOwned>(
    bytes: &[u8],
    stream: &MeasuredStream,
    minute: u64,
    head: &FactHead<ResourceSnapshot>,
    fields: impl for<'a> FnOnce(&'a Input) -> MeasuredReplayInput<'a>,
    binding_segments: impl FnOnce(&Input) -> Vec<(String, Binding)>,
) -> Result<PreviousMeasuredEvidence, MeasuredReplayReadError> {
    use MeasuredReplayReadError::Corrupt;

    if !completeness_retained_digest(Some(&head.evidence_id), &hash(bytes)) {
        return Err(Corrupt);
    }
    let retained: MeasuredManifest<Input> = serde_json::from_slice(bytes).map_err(|_| Corrupt)?;
    let original = fields(&retained.input);
    let frozen = retained.frozen.as_ref().ok_or(Corrupt)?;
    let manifest = MeasuredReplayManifest {
        scope: MeasuredManifestScope {
            version: retained.version,
            hold: retained.hold.as_deref(),
            minute: original.minute,
            stream: &original.stream.id,
            source: &original.stream.source_stream,
            epoch: &original.stream.source_epoch,
            owner: &original.stream.owner,
            namespace: &original.stream.namespace,
            resource: resource_bindings(original.resource),
        },
        fact_minute: frozen.fact().bucket_start,
        issuer: &original.stream.owner_issuer,
        sandbox: &original.stream.sandbox_id,
    };
    let target = MeasuredReplayTarget {
        scope: MeasuredRebuildScope {
            minute,
            stream: &stream.id,
            source: &stream.source_stream,
            epoch: &stream.source_epoch,
            owner: &stream.owner,
            namespace: &stream.namespace,
            resource: resource_bindings(&head.resource),
        },
        issuer: &stream.owner_issuer,
        sandbox: &stream.sandbox_id,
    };
    if !measured_replay_scope(&manifest, &target) {
        return Err(Corrupt);
    }
    let input_bytes = serde_json::to_vec(&(frozen.fact(), &head.resource)).map_err(|_| Corrupt)?;
    if !completeness_retained_digest(Some(&head.input_digest), &hash(&input_bytes)) {
        return Err(Corrupt);
    }
    Ok(PreviousMeasuredEvidence {
        fact: frozen.fact().clone(),
        bindings: original.bindings.to_vec(),
        support: binding_segments(&retained.input),
        observations: frozen.observed_support().map_err(|_| Corrupt)?,
    })
}

// formal: core — Preserve the original proof row, including the existing physical key. | diagnostic_keys::physical_binding_key
fn project_replay_binding(binding: &Binding) -> MeasuredReplayBinding<'_> {
    MeasuredReplayBinding {
        id: &binding.id,
        revision: binding.revision,
        physical_key: binding.physical_key(),
        sandbox: &binding.sandbox_id,
        owner: &binding.owner_subject,
        home: matches!(binding.kind, BindingKind::Home),
        verified: match binding.proof_status {
            ProofStatus::Verified => true,
            ProofStatus::Unattributed => false,
        },
    }
}

// formal: core — Supply the original current and retained proof records and stream identity. | measured_replay_rules::measured_bindings_invalidated
pub fn invalidates_measured_bindings(
    previous: &[Binding],
    current: &[Binding],
    stream: &MeasuredStream,
    metric: usize,
) -> bool {
    let previous: Vec<_> = previous.iter().map(project_replay_binding).collect();
    let current: Vec<_> = current.iter().map(project_replay_binding).collect();
    measured_bindings_invalidated(
        &previous,
        &current,
        &stream.sandbox_id,
        &stream.owner,
        metric,
    )
}

// formal: core — Borrow the original assignment coordinates with the established physical key. | diagnostic_keys::physical_binding_key
fn project_replay_assignment(binding: &Binding) -> MeasuredReplayAssignment<'_> {
    MeasuredReplayAssignment {
        binding: project_replay_binding(binding),
        deployment: &binding.deployment,
        native_sandbox_uid: &binding.native_sandbox_uid,
        pod_name: binding.pod_name.as_deref(),
        pod_uid: binding.pod_uid.as_deref(),
        volume_name: &binding.volume_name,
        volume_uid: &binding.volume_uid,
        claim_uid: &binding.claim_uid,
        runtime_container_id: binding.runtime_container_id.as_deref(),
        restart_count: binding.restart_count,
        runtime_generation: binding.runtime_generation,
    }
}

// formal: core — Preserve the original identity and clip the verified binding interval to the current window. | range::Range::intersect
fn project_physical_support<'a>(
    id: &'a str,
    binding: &'a Binding,
    window: Range,
) -> MeasuredPhysicalSupport<'a> {
    MeasuredPhysicalSupport {
        original_id: id,
        assignment: project_replay_assignment(binding),
        range: binding.range(window.to).intersect(window),
    }
}

// formal: core — Project both sides of physical support and sort candidates by their exact clipped start. | measured_replay_rules::replay_retains_physical
pub fn retains_measured_physical(
    previous: &[(String, Binding)],
    current: &[(String, Binding)],
    stream: &MeasuredStream,
    window: Range,
    metric: usize,
) -> bool {
    let previous: Vec<_> = previous
        .iter()
        .map(|(id, row)| project_physical_support(id, row, window))
        .collect();
    let mut current: Vec<_> = current
        .iter()
        .map(|(id, row)| project_physical_support(id, row, window))
        .collect();
    current.sort_by_key(|row| row.range.from);
    replay_retains_physical(
        &previous,
        &current,
        &stream.sandbox_id,
        &stream.owner,
        metric,
    )
}

// formal: core — Preserve the exact coordinates of the finite locations returned by observation. | measured_replay_rules::replay_sample_key
fn sample_range(from: f64, to: f64) -> Range {
    Range {
        from: replay_sample_key(from.to_bits()),
        to: replay_sample_key(to.to_bits()),
    }
}

// formal: core — Project the exact observed coordinates and both sets of binding rows into the sample coverage check. | measured_replay_rules::replay_retains_samples
pub fn retains_measured_samples(
    previous: &PreviousMeasuredEvidence,
    current: &[(String, Binding)],
    observations: &[ObservedSupport],
    window: Range,
    metric: usize,
) -> bool {
    let segments: Vec<_> = previous
        .support
        .iter()
        .map(|(id, binding)| MeasuredReplaySegment {
            id: &binding.id,
            value: project_physical_support(id, binding, window),
        })
        .collect();
    let current: Vec<_> = current
        .iter()
        .map(|(id, row)| project_physical_support(id, row, window))
        .collect();
    let previous: Vec<_> = previous
        .observations
        .iter()
        .map(|row| MeasuredRetainedSample {
            binding_id: &row.binding_id,
            metric: row.metric.index(),
            spans: row
                .intervals
                .iter()
                .map(|&(from, to)| sample_range(from, to))
                .collect(),
        })
        .collect();
    let mut observations: Vec<_> = observations
        .iter()
        .flat_map(|row| {
            row.intervals
                .iter()
                .map(move |&(from, to)| MeasuredSampleSpan {
                    binding_id: &row.binding_id,
                    metric: row.metric.index(),
                    range: sample_range(from, to),
                })
        })
        .collect();
    observations.sort_by_key(|span| span.range.from);
    replay_retains_samples(&segments, &previous, &current, &observations, metric)
}
