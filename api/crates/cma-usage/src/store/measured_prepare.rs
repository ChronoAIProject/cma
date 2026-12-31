//! Prepare a measured minute from the original capture-store snapshot.
use crate::{
    allocated_inventory::INVENTORY,
    allocated_project::{read_capture, ProjectionTransaction, CAPTURES, STREAMS},
    allocated_stream_records::{decode, number, Captured, ResourceSnapshot, Stream},
    measured_export_keys::{self as keys, KeyError},
    measured_export_records::{BindingProof, FactHead, MeasuredLease, MeasuredStream},
    measured_prepare_rules::{
        measured_prepare_binding_header, measured_prepare_bridge, measured_prepare_endpoint,
        measured_prepare_home_merge, measured_prepare_inventory, measured_prepare_lifecycle,
        measured_prepare_local_binding, measured_prepare_minute, measured_prepare_query_range,
        measured_prepare_revision, measured_prepare_runtime_merge, measured_prepare_segment,
        measured_prepare_segment_indices, measured_prepare_source, MeasuredCaptureSubject,
        MeasuredDecodedBinding, MeasuredLifecycleCapture, MeasuredPrepareBridgeBinding,
        MeasuredPrepareResource, MeasuredPrepareSource, MeasuredStoredBinding,
    },
    measured_replay::{
        read_previous_measured_evidence, MeasuredReplayInput, MeasuredReplayReadError,
        PreviousMeasuredEvidence,
    },
    metric_bindings,
    sandbox_metrics::{Binding, BindingKind, ProofStatus, Range},
    sandbox_usage_evidence::ExpectedMinute,
    store::usage_reports::CONTROL,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

#[derive(Debug)]
pub enum MeasuredPrepareError {
    Unavailable,
    Corrupt,
    AllocatedRecord,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredInput {
    pub stream: MeasuredStream,
    pub minute: u64,
    pub replay: bool,
    pub mapping_revision: i64,
    pub captures: Vec<Captured>,
    pub bindings: Vec<Binding>,
    pub bridges: Vec<BindingProof<ResourceSnapshot>>,
    pub expected: ExpectedMinute,
    pub resource: ResourceSnapshot,
    pub hold: Option<String>,
    pub predecessor: Option<FactHead<ResourceSnapshot>>,
    #[serde(skip)]
    pub previous_evidence: Option<PreviousMeasuredEvidence>,
}

impl MeasuredInput {
    // formal: core — Preserve the native minute arithmetic on the admitted BSON coordinate. | measured_prepare_rules::measured_prepare_query_range
    pub fn range(&self) -> Range {
        measured_prepare_query_range(self.minute)
    }

    // formal: core — Return the binding values from the same segment decision, in order. | measured_prepare_rules::measured_prepare_segment_indices
    pub fn bindings(&self) -> Vec<Binding> {
        self.binding_segments()
            .into_iter()
            .map(|(_, binding)| binding)
            .collect()
    }

    // formal: core — Select matching retained proofs in order and clip only the attributed segments. | measured_prepare_rules::measured_prepare_segment_indices
    pub fn binding_segments(&self) -> Vec<(String, Binding)> {
        let proof_ids: Vec<_> = self
            .bridges
            .iter()
            .map(|proof| proof.binding.id.as_str())
            .collect();
        let mut result = Vec::new();
        for binding in &self.bindings {
            if !measured_prepare_local_binding(
                &self.stream.sandbox_id,
                &self.stream.owner,
                &binding.sandbox_id,
                &binding.owner_subject,
            ) {
                result.push((binding.id.clone(), binding.clone()));
                continue;
            }
            let selected = measured_prepare_segment_indices(&binding.id, &proof_ids);
            if selected.is_empty() {
                let mut unattributed = binding.clone();
                unattributed.proof_status = ProofStatus::Unattributed;
                result.push((binding.id.clone(), unattributed));
            }
            for index in selected {
                let proof = &self.bridges[index];
                let range = measured_prepare_segment(
                    binding.valid_from,
                    binding.valid_until,
                    binding.observed_at,
                    proof.verified_from,
                    proof.verified_until,
                );
                let mut segment = binding.clone();
                segment.id = format!("{}/{:016x}", binding.id, proof.verified_from);
                segment.valid_from = range.from;
                segment.valid_until = Some(range.to);
                result.push((binding.id.clone(), segment));
            }
        }
        result
    }
}

// formal: core — Read the selected original stream minute after Usage applies the close delay and replay bounds. | measured_prepare_rules::measured_prepare_minute
pub async fn prepare_measured(
    io: &impl ProjectionTransaction,
    lease: &MeasuredLease,
) -> Result<Option<MeasuredInput>, MeasuredPrepareError> {
    let stream = &lease.stream;
    let Some(selected) = measured_prepare_minute(
        lease.now,
        stream.capture_start,
        stream.next_minute,
        stream.replay_minute,
        stream.replay_turn,
    ) else {
        return Ok(None);
    };
    read_measured_input(io, stream, selected.minute, selected.replay)
        .await
        .map(Some)
}

// formal: core — Use one MongoDB snapshot and the verified source, lifecycle and bridge decisions. | measured_prepare_rules::measured_prepare_bridge
async fn read_measured_input(
    io: &impl ProjectionTransaction,
    stream: &MeasuredStream,
    minute: u64,
    replay: bool,
) -> Result<MeasuredInput, MeasuredPrepareError> {
    let mut session = io
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| MeasuredPrepareError::Unavailable)?;
    let control = io
        .collection(CONTROL)
        .find_one(doc! {"_id":"observer"})
        .session(&mut session)
        .await
        .map_err(|_| MeasuredPrepareError::Unavailable)?
        .ok_or(MeasuredPrepareError::Corrupt)?;
    let revision = measured_prepare_revision(
        control
            .get_i64("revision")
            .map_err(|_| MeasuredPrepareError::Unavailable)?,
    )
    .ok_or(MeasuredPrepareError::Corrupt)?;
    let source = Stream::read(
        &io.collection(STREAMS)
            .find_one(doc! {"_id":&stream.source_stream})
            .session(&mut session)
            .await
            .map_err(|_| MeasuredPrepareError::Unavailable)?
            .ok_or(MeasuredPrepareError::Corrupt)?,
    )
    .map_err(|_| MeasuredPrepareError::AllocatedRecord)?;
    if !measured_prepare_source(
        &MeasuredPrepareSource {
            epoch: &stream.source_epoch,
            owner: &stream.owner,
            namespace: &stream.namespace,
        },
        &MeasuredPrepareSource {
            epoch: &source.source_epoch,
            owner: &source.owner,
            namespace: &source.namespace,
        },
    ) {
        return Err(MeasuredPrepareError::Corrupt);
    }
    let minute_end = measured_prepare_endpoint(minute, 60);
    let end_bson = number(minute_end).map_err(|_| MeasuredPrepareError::AllocatedRecord)?;
    let start_bson = number(minute).map_err(|_| MeasuredPrepareError::AllocatedRecord)?;
    let mut cursor = io
        .collection(CAPTURES)
        .find(doc! {"stream_id":&stream.source_stream,
        "record.source.started_at":{"$lt":end_bson},"record.source.ended_at":{"$gt":start_bson}})
        .sort(doc! {"revision":1})
        .limit(65)
        .max_time(Duration::from_secs(2))
        .session(&mut session)
        .await
        .map_err(|_| MeasuredPrepareError::Unavailable)?;
    let mut captures = Vec::new();
    while let Some(row) = cursor
        .next(&mut session)
        .await
        .transpose()
        .map_err(|_| MeasuredPrepareError::Unavailable)?
    {
        captures.push(read_capture(&row).map_err(|_| MeasuredPrepareError::AllocatedRecord)?);
    }
    if !measured_prepare_inventory(captures.len(), false) {
        return Err(MeasuredPrepareError::Unavailable);
    }
    let lifecycle_captures: Vec<_> = captures
        .iter()
        .map(|capture| {
            let event = &capture.source;
            MeasuredLifecycleCapture {
                subject: MeasuredCaptureSubject {
                    stream: &capture.stream_id,
                    owner: event.owner.as_str(),
                    sandbox: event.sandbox_id.as_str(),
                },
                time: Range {
                    from: event.started_at,
                    to: event.ended_at,
                },
                source_gap: capture.source_gap,
                running: event.allocation.running,
                disk_gib: event.allocation.disk_gib,
                resource: prepare_resource(&capture.resource),
            }
        })
        .collect();
    let lifecycle = measured_prepare_lifecycle(
        &MeasuredCaptureSubject {
            stream: &source.id,
            owner: &stream.owner,
            sandbox: &stream.sandbox_id,
        },
        Range {
            from: minute,
            to: minute_end,
        },
        &lifecycle_captures,
    )
    .ok_or(MeasuredPrepareError::Corrupt)?;
    let expected = ExpectedMinute {
        sandbox_id: stream.sandbox_id.clone(),
        owner: stream.owner.clone(),
        bucket_start: minute,
        compute: lifecycle.compute,
        home: lifecycle.home,
    };
    let mut resource = ResourceSnapshot {
        runtime_id: lifecycle.resource.runtime_id.map(str::to_owned),
        runtime_generation: lifecycle.resource.runtime_generation,
        home_id: lifecycle.resource.home_id.map(str::to_owned),
        home_generation: lifecycle.resource.home_generation.map(str::to_owned),
    };
    let mut hold = lifecycle.hold.map(str::to_owned);
    let time = doc! {"valid_from":{"$lt":end_bson},"$or":[{"valid_until":null},{"valid_until":{"$gt":start_bson}}]};
    let mut filter = time.clone();
    filter.insert("sandbox_id", &stream.sandbox_id);
    let mut bindings = measured_bindings(io, filter, &mut session).await?;
    let physical: Vec<_> = bindings.values().map(Binding::physical_key).collect();
    if !physical.is_empty() {
        let mut filter = time;
        filter.insert("physical_key", doc! {"$in":physical});
        bindings.extend(measured_bindings(io, filter, &mut session).await?);
    }
    if !measured_prepare_inventory(bindings.len(), false) {
        return Err(MeasuredPrepareError::Unavailable);
    }
    let retained_resources: Vec<_> = lifecycle_captures.iter().map(|row| row.resource).collect();
    let mut bridges = Vec::new();
    for binding in bindings.values().filter(|binding| {
        measured_prepare_local_binding(
            &stream.sandbox_id,
            &stream.owner,
            &binding.sandbox_id,
            &binding.owner_subject,
        )
    }) {
        let mut filter =
            keys::page(&keys::bridge(&binding.id), None).map_err(|error| match error {
                KeyError::Unavailable => MeasuredPrepareError::Unavailable,
                KeyError::Corrupt => MeasuredPrepareError::Corrupt,
            })?;
        filter.insert("record.verified_from", doc! {"$lt":end_bson});
        filter.insert("record.verified_until", doc! {"$gt":start_bson});
        let mut cursor = io
            .collection(INVENTORY)
            .find(filter)
            .limit(65)
            .max_time(Duration::from_secs(2))
            .session(&mut session)
            .await
            .map_err(|_| MeasuredPrepareError::Unavailable)?;
        while let Some(row) = cursor
            .next(&mut session)
            .await
            .transpose()
            .map_err(|_| MeasuredPrepareError::Unavailable)?
        {
            if !measured_prepare_inventory(bridges.len(), true) {
                return Err(MeasuredPrepareError::Unavailable);
            }
            let bridge: BindingProof<ResourceSnapshot> =
                decode(&row).map_err(|_| MeasuredPrepareError::AllocatedRecord)?;
            let plan = measured_prepare_bridge(
                &MeasuredPrepareBridgeBinding {
                    id: &binding.id,
                    physical_key: &binding.physical_key(),
                    sandbox: &binding.sandbox_id,
                    owner: &binding.owner_subject,
                },
                &MeasuredPrepareBridgeBinding {
                    id: &bridge.binding.id,
                    physical_key: &bridge.binding.physical_key(),
                    sandbox: &bridge.binding.sandbox_id,
                    owner: &bridge.binding.owner_subject,
                },
                prepare_resource(&resource),
                prepare_resource(&bridge.resource),
                &retained_resources,
                binding.kind == BindingKind::Home,
            );
            if plan.merge_resource {
                match binding.kind {
                    BindingKind::Compute => {
                        merge_runtime(&mut resource, &bridge.resource, &mut hold)
                    }
                    BindingKind::Home => merge_home(&mut resource, &bridge.resource, &mut hold),
                }
            }
            if plan.retain_proof {
                bridges.push(bridge);
            } else {
                hold = Some("resource_attribution_conflict".into());
            }
        }
    }
    let predecessor = io
        .collection(INVENTORY)
        .find_one(doc! {"_id":keys::id(&keys::head(&stream.id,minute))})
        .session(&mut session)
        .await
        .map_err(|_| MeasuredPrepareError::Unavailable)?
        .as_ref()
        .map(decode)
        .transpose()
        .map_err(|_| MeasuredPrepareError::AllocatedRecord)?;
    let previous_evidence = match &predecessor {
        Some(head) => Some(
            read_previous_measured_evidence(
                io,
                &mut session,
                stream,
                minute,
                head,
                |input: &MeasuredInput| MeasuredReplayInput {
                    minute: input.minute,
                    stream: &input.stream,
                    resource: &input.resource,
                    bindings: &input.bindings,
                },
                MeasuredInput::binding_segments,
            )
            .await
            .map_err(|error| match error {
                MeasuredReplayReadError::Driver(_) => MeasuredPrepareError::Unavailable,
                MeasuredReplayReadError::Corrupt => MeasuredPrepareError::Corrupt,
            })?,
        ),
        None => None,
    };
    Ok(MeasuredInput {
        stream: stream.clone(),
        minute,
        replay,
        mapping_revision: revision,
        captures,
        bindings: bindings.into_values().collect(),
        bridges,
        expected,
        resource,
        hold,
        predecessor,
        previous_evidence,
    })
}

// formal: core — Decode the MongoDB rows and require the actual stored binding header. | measured_prepare_rules::measured_prepare_binding_header
async fn measured_bindings(
    io: &impl ProjectionTransaction,
    filter: Document,
    session: &mut ClientSession,
) -> Result<BTreeMap<String, Binding>, MeasuredPrepareError> {
    let mut cursor = io
        .collection(metric_bindings::COLLECTION)
        .find(filter)
        .limit(65)
        .max_time(Duration::from_secs(2))
        .session(&mut *session)
        .await
        .map_err(|_| MeasuredPrepareError::Unavailable)?;
    let mut result = BTreeMap::new();
    while let Some(row) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(|_| MeasuredPrepareError::Unavailable)?
    {
        let binding: Binding = decode(&row).map_err(|_| MeasuredPrepareError::AllocatedRecord)?;
        if !measured_prepare_binding_header(
            &MeasuredStoredBinding {
                id: row.get_str("_id").ok(),
                revision: row.get_i64("revision").ok(),
                physical_key: row.get_str("physical_key").ok(),
            },
            &MeasuredDecodedBinding {
                id: &binding.id,
                revision: binding.revision,
                physical_key: &binding.physical_key(),
            },
        ) {
            return Err(MeasuredPrepareError::Corrupt);
        }
        result.insert(binding.id.clone(), binding);
    }
    if !measured_prepare_inventory(result.len(), false) {
        return Err(MeasuredPrepareError::Unavailable);
    }
    Ok(result)
}

// formal: core — Apply Usage's projected runtime coordinate and optional hold. | measured_prepare_rules::measured_prepare_runtime_merge
fn merge_runtime(
    target: &mut ResourceSnapshot,
    source: &ResourceSnapshot,
    hold: &mut Option<String>,
) {
    let plan = measured_prepare_runtime_merge(
        (target.runtime_id.as_deref(), target.runtime_generation),
        (source.runtime_id.as_deref(), source.runtime_generation),
    );
    if let Some(reason) = plan.hold {
        *hold = Some(reason.into());
    }
    if plan.use_incoming {
        target.runtime_id = source.runtime_id.clone();
        target.runtime_generation = source.runtime_generation;
    }
}

// formal: core — Apply Usage's projected Home coordinate and optional hold. | measured_prepare_rules::measured_prepare_home_merge
fn merge_home(target: &mut ResourceSnapshot, source: &ResourceSnapshot, hold: &mut Option<String>) {
    let plan = measured_prepare_home_merge(
        (target.home_id.as_deref(), target.home_generation.as_deref()),
        (source.home_id.as_deref(), source.home_generation.as_deref()),
    );
    if let Some(reason) = plan.hold {
        *hold = Some(reason.into());
    }
    if plan.use_incoming {
        target.home_id = source.home_id.clone();
        target.home_generation = source.home_generation.clone();
    }
}

// formal: no decision — Borrow the two original resource coordinates for typed preparation.
fn prepare_resource(resource: &ResourceSnapshot) -> MeasuredPrepareResource<'_> {
    MeasuredPrepareResource {
        runtime_id: resource.runtime_id.as_deref(),
        runtime_generation: resource.runtime_generation,
        home_id: resource.home_id.as_deref(),
        home_generation: resource.home_generation.as_deref(),
    }
}
