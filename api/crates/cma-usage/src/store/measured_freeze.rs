//! Freeze a measured publication with its original capture and manifest bytes.
use crate::{
    allocated_payload::billing_id,
    allocated_stream_records::{hash, ResourceSnapshot},
    completeness_publication_rules::CompletenessBindings,
    measured_export_records::{FactHead, MeasuredStream},
    measured_freeze_rules::{
        measured_freeze_evidence, measured_freeze_hold, measured_freeze_identity,
        measured_manifest_size_admitted, measured_rejected_sample_bits, MeasuredFreezeEvidence,
        RejectedSampleBits,
    },
    sandbox_metrics::Binding,
    sandbox_usage_evidence::{freeze_measured, ExpectedMinute, FrozenMeasuredMinute},
};
use cma_sandbox_contract::sandbox_metrics::PhysicalSeries;
use cma_types::operation_keys::DeterministicKeyTree;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename = "Manifest", deny_unknown_fields)]
pub struct MeasuredManifest<Input> {
    pub version: u8,
    pub retained_from: Option<String>,
    pub input: Input,
    pub frozen: Option<FrozenMeasuredMinute>,
    pub hold: Option<String>,
    pub rejected_samples: Vec<PhysicalSeries>,
    pub rejected_sample_bits: Vec<Vec<[String; 2]>>,
}

pub struct MeasuredPublication<Input> {
    pub manifest: MeasuredManifest<Input>,
    pub bytes: Vec<u8>,
    pub digest: String,
    pub result_digest: Option<String>,
    pub event_id: String,
    pub opening_id: String,
    pub fact_id: String,
}

pub struct MeasuredFreezeSource<'a> {
    pub stream: &'a MeasuredStream,
    pub minute: u64,
    pub expected: &'a ExpectedMinute,
    pub bindings: Vec<Binding>,
    pub resource: &'a ResourceSnapshot,
    pub hold: Option<&'a str>,
    pub predecessor: Option<&'a FactHead<ResourceSnapshot>>,
}

#[derive(Debug)]
pub enum MeasuredFreezeError<E> {
    InvalidInput,
    ManifestBound,
    Corrupt,
    Refresh(E),
}

// formal: no decision — Borrow the stored runtime and Home identity fields.
fn resource_bindings(value: &ResourceSnapshot) -> CompletenessBindings<'_> {
    CompletenessBindings {
        compute: value.runtime_id.as_deref(),
        compute_generation: value.runtime_generation,
        home: value.home_id.as_deref(),
        home_generation: value.home_generation.as_deref(),
    }
}

// formal: core — Convert the original IEEE-754 fields to integers in series and sample order. | measured_freeze_rules::measured_rejected_sample_bits
fn rejected_bits(series: &[PhysicalSeries]) -> Option<Vec<Vec<[String; 2]>>> {
    let projected: Vec<_> = series
        .iter()
        .map(|line| {
            line.samples
                .iter()
                .map(|sample| RejectedSampleBits {
                    timestamp: sample.at.to_bits(),
                    value: sample.value.map(f64::to_bits),
                })
                .collect()
        })
        .collect();
    measured_rejected_sample_bits(&projected)
}

// formal: core — Apply the frozen evidence disposition and pass the original retained identity to the publication rules. | measured_freeze_rules::measured_freeze_evidence
pub fn freeze_measured_publication<Input: Serialize, E>(
    input: Input,
    series: Vec<PhysicalSeries>,
    complete: bool,
    source: impl for<'a> FnOnce(&'a Input) -> MeasuredFreezeSource<'a>,
    refresh: impl FnOnce(&Input, Option<&FrozenMeasuredMinute>, bool) -> Result<Option<String>, E>,
) -> Result<MeasuredPublication<Input>, MeasuredFreezeError<E>> {
    let source = source(&input);
    let observed = freeze_measured(
        source.expected.clone(),
        source.bindings,
        series.clone(),
        complete,
    );
    let (frozen, rejected_samples, rejected_sample_bits, attribution) =
        match measured_freeze_evidence(observed) {
            MeasuredFreezeEvidence::Frozen(value) => (Some(value), vec![], vec![], None),
            MeasuredFreezeEvidence::RejectedAttribution => {
                let bits = rejected_bits(&series).ok_or(MeasuredFreezeError::InvalidInput)?;
                (None, series, bits, Some("physical_attribution_conflict"))
            }
            MeasuredFreezeEvidence::Invalid => return Err(MeasuredFreezeError::InvalidInput),
        };

    let previous = source
        .predecessor
        .map(|head| resource_bindings(&head.resource));
    let hold = match measured_freeze_hold(
        source.hold,
        attribution,
        previous.as_ref(),
        &resource_bindings(source.resource),
    ) {
        Some(reason) => Some(reason.to_owned()),
        None => refresh(&input, frozen.as_ref(), complete).map_err(MeasuredFreezeError::Refresh)?,
    };
    let result_digest = frozen.as_ref().map(|value| {
        hash(&serde_json::to_vec(&(value.fact(), source.resource)).expect("finite integer fact"))
    });
    let fact_key = DeterministicKeyTree::new(
        &source.stream.id,
        &source.stream.source_epoch,
        source.minute,
    );
    let identity = measured_freeze_identity(
        source
            .predecessor
            .map(|head| (head.fact_id.as_str(), head.revision)),
    )
    .ok_or(MeasuredFreezeError::Corrupt)?;
    let fact_id = match identity.retained_fact {
        Some(id) => id.to_owned(),
        None => billing_id(&fact_key, "measured-fact", ""),
    };
    let event_key = DeterministicKeyTree::new(&source.stream.id, &fact_id, identity.revision);
    let manifest = MeasuredManifest {
        version: 1,
        retained_from: None,
        input,
        frozen,
        hold,
        rejected_samples,
        rejected_sample_bits,
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|_| MeasuredFreezeError::Corrupt)?;
    if !measured_manifest_size_admitted(bytes.len()) {
        return Err(MeasuredFreezeError::ManifestBound);
    }
    Ok(MeasuredPublication {
        digest: hash(&bytes),
        manifest,
        bytes,
        result_digest,
        event_id: billing_id(&event_key, "measured-event", ""),
        opening_id: billing_id(&event_key, "measured-opening", ""),
        fact_id,
    })
}
