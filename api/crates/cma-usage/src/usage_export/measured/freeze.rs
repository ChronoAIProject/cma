use super::input::MeasuredInput;
use super::MeasuredFormatError;
use crate::sandbox_usage_evidence::{freeze_measured, FrozenMeasuredMinute, MeasuredError};
use crate::usage_export::allocated_payload::billing_id;
use crate::usage_export::measured_publication_rules::{
    manifest_size_allowed, measured_revision, publication_hold,
};
use crate::usage_export::records::hash;
use cma_sandbox_contract::sandbox_metrics::PhysicalSeries;
use cma_types::operation_keys::DeterministicKeyTree;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u8,
    pub retained_from: Option<String>,
    pub input: MeasuredInput,
    pub frozen: Option<FrozenMeasuredMinute>,
    pub hold: Option<String>,
    pub rejected_samples: Vec<PhysicalSeries>,
    pub rejected_sample_bits: Vec<Vec<[String; 2]>>,
}

pub struct MeasuredPublication {
    pub manifest: Manifest,
    pub bytes: Vec<u8>,
    pub digest: String,
    pub result_digest: Option<String>,
    pub event_id: String,
    pub opening_id: String,
    pub fact_id: String,
}

impl MeasuredInput {
    // formal: core — Verus checks revision, hold priority and manifest size. The codecs handle sample integration, retained bytes and identifiers. | usage_export::measured_publication_rules::measured_revision
    pub fn freeze(
        self,
        series: Vec<PhysicalSeries>,
        complete: bool,
    ) -> Result<MeasuredPublication, MeasuredFormatError> {
        let (frozen, rejected_samples, rejected_sample_bits, attribution_conflict) =
            match freeze_measured(
                self.expected.clone(),
                self.bindings(),
                series.clone(),
                complete,
            ) {
                Ok(value) => (Some(value), vec![], vec![], false),
                Err(MeasuredError::Attribution) => {
                    let bits = series
                        .iter()
                        .map(|s| {
                            s.samples
                                .iter()
                                .map(|s| {
                                    let value = s.value.ok_or(MeasuredFormatError::Unavailable)?;
                                    Ok([
                                        format!("{:016x}", s.at.to_bits()),
                                        format!("{:016x}", value.to_bits()),
                                    ])
                                })
                                .collect::<Result<Vec<_>, MeasuredFormatError>>()
                        })
                        .collect::<Result<Vec<_>, MeasuredFormatError>>()?;
                    (None, series, bits, true)
                }
                Err(_) => return Err(MeasuredFormatError::Unavailable),
            };
        let mut hold = publication_hold(
            self.hold.as_deref(),
            attribution_conflict,
            self.predecessor
                .as_ref()
                .is_some_and(|h| h.resource != self.resource),
        )
        .map(str::to_owned);
        if hold.is_none() {
            hold = self.refresh_hold(frozen.as_ref(), complete)?;
        }
        let result_digest = frozen.as_ref().map(|f| {
            hash(&serde_json::to_vec(&(f.fact(), &self.resource)).expect("finite integer fact"))
        });
        let fact_key =
            DeterministicKeyTree::new(&self.stream.id, &self.stream.source_epoch, self.minute);
        let fact_id = self.predecessor.as_ref().map_or_else(
            || billing_id(&fact_key, "measured-fact", ""),
            |head| head.fact_id.clone(),
        );
        let revision = measured_revision(self.predecessor.as_ref().map(|head| head.revision))
            .map_err(|_| MeasuredFormatError::Corrupt)?;
        let event_key = DeterministicKeyTree::new(&self.stream.id, &fact_id, revision);
        let manifest = Manifest {
            version: 1,
            retained_from: None,
            input: self,
            frozen,
            hold,
            rejected_samples,
            rejected_sample_bits,
        };
        let bytes = serde_json::to_vec(&manifest).map_err(|_| MeasuredFormatError::Corrupt)?;
        if !manifest_size_allowed(bytes.len()) {
            return Err(MeasuredFormatError::Unavailable);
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_manifest_keeps_exact_wire_bytes() {
        let bytes = concat!(
            r#"{"version":1,"retained_from":null,"input":{"stream":{"id":"stream","source_stream":"source","#,
            r#""source_epoch":"epoch","namespace":"namespace","owner":"owner","owner_issuer":"issuer","#,
            r#""sandbox_id":"sandbox","capture_start":120,"tracking_started_at":61,"next_minute":180,"#,
            r#""replay_minute":120,"replay_turn":false,"sequence":0,"previous_digest":null},"minute":120,"#,
            r#""replay":false,"mapping_revision":7,"captures":[],"bindings":[],"bridges":[],"expected":{"#,
            r#""sandbox_id":"sandbox","owner":"owner","bucket_start":120,"compute":[],"home":[]},"resource":{"#,
            r#""runtime_id":null,"runtime_generation":null,"home_id":null,"home_generation":null},"#,
            r#""hold":null,"predecessor":null},"frozen":null,"hold":"fixture_hold","rejected_samples":[],"#,
            r#""rejected_sample_bits":[]}"#,
        );
        let manifest: Manifest = serde_json::from_str(bytes).unwrap();
        assert_eq!(serde_json::to_string(&manifest).unwrap(), bytes);
        assert_eq!(manifest.input.mapping_revision, 7);
        assert_eq!(manifest.input.expected.bucket_start, 120);
        assert_eq!(manifest.hold.as_deref(), Some("fixture_hold"));
    }
}
