use super::*;
use crate::store::{sandbox_metric_bindings, usage_reports};
use cma_usage::measured_prepare_rules::{
    measured_prepare_binding_header, measured_prepare_bridge, measured_prepare_home_merge,
    measured_prepare_inventory, measured_prepare_lifecycle, measured_prepare_minute,
    measured_prepare_revision, measured_prepare_runtime_merge, measured_prepare_source,
    MeasuredCaptureSubject, MeasuredDecodedBinding, MeasuredLifecycleCapture,
    MeasuredPrepareBridgeBinding, MeasuredPrepareResource, MeasuredPrepareSource,
    MeasuredStoredBinding,
};
use cma_usage::measured_replay::{
    read_previous_measured_evidence, MeasuredReplayInput, MeasuredReplayReadError,
    PreviousMeasuredEvidence,
};
use layer2_core::sandbox_metrics::{Binding, BindingKind, ProofStatus, Range};
use layer2_core::sandbox_usage_evidence::ExpectedMinute;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MeasuredInput {
    pub(super) stream: MeasuredStream,
    pub(super) minute: u64,
    pub(super) replay: bool,
    pub(super) mapping_revision: i64,
    pub(super) captures: Vec<Captured>,
    pub(super) bindings: Vec<Binding>,
    pub(super) bridges: Vec<BindingProof>,
    pub(super) expected: ExpectedMinute,
    pub(super) resource: ResourceSnapshot,
    pub(super) hold: Option<String>,
    pub(super) predecessor: Option<FactHead>,
    #[serde(skip)]
    pub(super) previous_evidence: Option<PreviousMeasuredEvidence>,
}

impl MeasuredInput {
    pub(crate) fn range(&self) -> Range {
        Range {
            from: self.minute.saturating_sub(120),
            to: self.minute + 180,
        }
    }

    pub(crate) fn bindings(&self) -> Vec<Binding> {
        self.binding_segments()
            .into_iter()
            .map(|(_, binding)| binding)
            .collect()
    }

    pub(super) fn binding_segments(&self) -> Vec<(String, Binding)> {
        let mut result = Vec::new();
        for binding in &self.bindings {
            if binding.sandbox_id != self.stream.sandbox_id
                || binding.owner_subject != self.stream.owner
            {
                result.push((binding.id.clone(), binding.clone()));
                continue;
            }
            let proofs: Vec<_> = self
                .bridges
                .iter()
                .filter(|p| p.binding.id == binding.id)
                .collect();
            if proofs.is_empty() {
                let mut binding = binding.clone();
                binding.proof_status = ProofStatus::Unattributed;
                result.push((binding.id.clone(), binding));
            } else {
                for proof in proofs {
                    let original_id = binding.id.clone();
                    let mut binding = binding.clone();
                    binding.id = format!("{}/{:016x}", binding.id, proof.verified_from);
                    binding.valid_from = binding.valid_from.max(proof.verified_from);
                    binding.valid_until = Some(
                        binding
                            .range(u64::MAX)
                            .to
                            .min(proof.verified_until)
                            .max(binding.valid_from),
                    );
                    result.push((original_id, binding));
                }
            }
        }
        result
    }
}

impl CaptureStore {
    // formal: core — Read the selected original stream minute after Usage applies the close delay and replay bounds. | cma_usage::measured_prepare_rules::measured_prepare_minute
    pub(crate) async fn prepare_measured(
        &self,
        lease: &MeasuredLease,
    ) -> Result<Option<MeasuredInput>, SandboxStoreError> {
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
        self.read_measured_input(stream, selected.minute, selected.replay)
            .await
            .map(Some)
    }

    async fn read_measured_input(
        &self,
        stream: &MeasuredStream,
        minute: u64,
        replay: bool,
    ) -> Result<MeasuredInput, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let control = self
            .collection(usage_reports::CONTROL)
            .find_one(doc! {"_id":"observer"})
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?;
        let revision = measured_prepare_revision(control.get_i64("revision").map_err(unavailable)?)
            .ok_or_else(corrupt)?;
        let source = read_stream(
            &self
                .collection(STREAMS)
                .find_one(doc! {"_id":&stream.source_stream})
                .session(&mut session)
                .await
                .map_err(unavailable)?
                .ok_or_else(corrupt)?,
        )?;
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
            return Err(corrupt());
        }
        let mut cursor = self.collection(CAPTURES).find(doc! {"stream_id":&stream.source_stream,
            "record.source.started_at":{"$lt":number(minute + 60)?},"record.source.ended_at":{"$gt":number(minute)?}})
            .sort(doc! {"revision":1}).limit(65).max_time(std::time::Duration::from_secs(2))
            .session(&mut session).await.map_err(unavailable)?;
        let mut captures = Vec::new();
        while let Some(row) = cursor
            .next(&mut session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            captures.push(super::super::read_capture(&row)?);
        }
        if !measured_prepare_inventory(captures.len(), false) {
            return Err(unavailable("minute source bound"));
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
                to: minute + 60,
            },
            &lifecycle_captures,
        )
        .ok_or_else(corrupt)?;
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
        let time = doc! {"valid_from":{"$lt":number(minute+60)?},"$or":[{"valid_until":null},{"valid_until":{"$gt":number(minute)?}}]};
        let mut filter = time.clone();
        filter.insert("sandbox_id", &stream.sandbox_id);
        let mut bindings = self.measured_bindings(filter, &mut session).await?;
        let physical: Vec<_> = bindings.values().map(Binding::physical_key).collect();
        if !physical.is_empty() {
            let mut filter = time;
            filter.insert("physical_key", doc! {"$in":physical});
            bindings.extend(self.measured_bindings(filter, &mut session).await?);
        }
        if !measured_prepare_inventory(bindings.len(), false) {
            return Err(unavailable("minute binding bound"));
        }
        let retained_resources: Vec<_> =
            lifecycle_captures.iter().map(|row| row.resource).collect();
        let mut bridges = Vec::new();
        for binding in bindings
            .values()
            .filter(|b| b.sandbox_id == stream.sandbox_id && b.owner_subject == stream.owner)
        {
            let mut filter = keys::page(&keys::bridge(&binding.id), None)?;
            filter.insert("record.verified_from", doc! {"$lt":number(minute+60)?});
            filter.insert("record.verified_until", doc! {"$gt":number(minute)?});
            let mut cursor = self
                .collection(INVENTORY)
                .find(filter)
                .limit(65)
                .max_time(std::time::Duration::from_secs(2))
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            while let Some(row) = cursor
                .next(&mut session)
                .await
                .transpose()
                .map_err(unavailable)?
            {
                if !measured_prepare_inventory(bridges.len(), true) {
                    return Err(unavailable("bridge interval bound"));
                }
                let bridge: BindingProof = decode(&row)?;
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
        let predecessor = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::head(&stream.id,minute))})
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(decode)
            .transpose()?;
        let previous_evidence = match &predecessor {
            Some(head) => Some(
                read_previous_measured_evidence(
                    self,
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
                    MeasuredReplayReadError::Driver(error) => unavailable(error),
                    MeasuredReplayReadError::Corrupt => corrupt(),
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

    async fn measured_bindings(
        &self,
        filter: Document,
        session: &mut ClientSession,
    ) -> Result<BTreeMap<String, Binding>, SandboxStoreError> {
        let mut cursor = self
            .collection(sandbox_metric_bindings::COLLECTION)
            .find(filter)
            .limit(65)
            .max_time(std::time::Duration::from_secs(2))
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let mut result = BTreeMap::new();
        while let Some(row) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            let binding: Binding = decode(&row)?;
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
                return Err(corrupt());
            }
            result.insert(binding.id.clone(), binding);
        }
        if !measured_prepare_inventory(result.len(), false) {
            return Err(unavailable("minute binding bound"));
        }
        Ok(result)
    }
}

// formal: core — Apply Usage's projected runtime coordinate and optional hold. | cma_usage::measured_prepare_rules::measured_prepare_runtime_merge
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

// formal: core — Apply Usage's projected Home coordinate and optional hold. | cma_usage::measured_prepare_rules::measured_prepare_home_merge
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
