//! Retained evidence preparation for measured usage repair.

use super::{
    freeze::{Manifest, MeasuredPublication},
    keys,
    records::{digest, uuid, FactHead, MeasuredStream},
    MeasuredFormatError,
};
use crate::sandbox_usage_evidence::FrozenMeasuredMinute;
use crate::usage_export::{
    allocated_payload::billing_id,
    completeness_rules::retained_text_matches,
    measured_repair_rules::{
        repair_head_matches, repair_manifest_matches, repair_request_allowed, RepairManifestIndex,
        RepairScope,
    },
    records::hash,
};
use cma_types::operation_keys::DeterministicKeyTree;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredRepair {
    pub source_stream: String,
    pub minute: u64,
    pub evidence_digest: String,
    pub predecessor_event: String,
}

impl MeasuredRepair {
    // formal: blocked — Serde JSON and SHA-256 encode the typed key. uuid, digest and repair_request_allowed prove the input checks. | measured_usage::measured_repair_preserves_custody_and_predecessor
    pub fn key(&self, namespace: &str) -> Result<String, MeasuredFormatError> {
        if !repair_request_allowed(
            uuid(&self.source_stream),
            uuid(&self.predecessor_event),
            digest(&self.evidence_digest),
            self.minute,
        ) {
            return Err(MeasuredFormatError::Corrupt);
        }
        let bytes = serde_json::to_vec(self).map_err(|_| MeasuredFormatError::Corrupt)?;
        Ok(format!(
            "{}{}",
            keys::prefix("repair", namespace),
            hash(&bytes)
        ))
    }

    // formal: blocked — Serde JSON and frozen measured evidence recomputation supply the retained data. retained_text_matches and repair_manifest_matches prove custody. | measured_usage::measured_repair_preserves_custody_and_predecessor
    pub fn read_manifest<'a>(
        &'a self,
        stream: &'a MeasuredStream,
        bytes: &[u8],
    ) -> Result<RetainedRepair<'a>, MeasuredFormatError> {
        if !retained_text_matches(Some(&hash(bytes)), &self.evidence_digest) {
            return Err(MeasuredFormatError::Corrupt);
        }
        let manifest: Manifest =
            serde_json::from_slice(bytes).map_err(|_| MeasuredFormatError::Corrupt)?;
        let input = &manifest.input;
        let original = &input.stream;
        let index = RepairManifestIndex {
            version: manifest.version,
            has_hold: manifest.hold.is_some(),
            minute: input.minute,
            stream: &original.id,
            source: &original.source_stream,
            epoch: &original.source_epoch,
            owner: &original.owner,
            issuer: &original.owner_issuer,
            namespace: &original.namespace,
            sandbox: &original.sandbox_id,
        };
        let requested = RepairScope {
            minute: self.minute,
            stream: &stream.id,
            source: &self.source_stream,
            epoch: &stream.source_epoch,
            owner: &stream.owner,
            issuer: &stream.owner_issuer,
            namespace: &stream.namespace,
            sandbox: &stream.sandbox_id,
        };
        if !repair_manifest_matches(index, requested) {
            return Err(MeasuredFormatError::Corrupt);
        }
        let recomputed = manifest
            .frozen
            .as_ref()
            .ok_or(MeasuredFormatError::Corrupt)?
            .recompute_retained()
            .map_err(|_| MeasuredFormatError::Corrupt)?;
        Ok(RetainedRepair {
            manifest,
            recomputed,
            request: self,
            stream,
        })
    }
}

pub struct RetainedRepair<'a> {
    manifest: Manifest,
    recomputed: FrozenMeasuredMinute,
    request: &'a MeasuredRepair,
    stream: &'a MeasuredStream,
}

impl RetainedRepair<'_> {
    /// A changed head returns no publication.
    // formal: blocked — Serde JSON, SHA-256 and DeterministicKeyTree build the repair publication. repair_head_matches proves predecessor and resource custody. | measured_usage::measured_repair_preserves_custody_and_predecessor
    pub fn publication(
        self,
        head: FactHead,
    ) -> Result<Option<MeasuredPublication>, MeasuredFormatError> {
        if !repair_head_matches(
            &head.event_id,
            &self.request.predecessor_event,
            head.resource == self.manifest.input.resource,
        ) {
            return Ok(None);
        }
        let mut manifest = self.manifest;
        let result_digest = hash(
            &serde_json::to_vec(&(self.recomputed.fact(), &manifest.input.resource))
                .map_err(|_| MeasuredFormatError::Corrupt)?,
        );
        manifest.frozen = Some(self.recomputed);
        manifest.retained_from = Some(self.request.evidence_digest.clone());
        manifest.input.stream = self.stream.clone();
        manifest.input.predecessor = Some(head.clone());
        let bytes = serde_json::to_vec(&manifest).map_err(|_| MeasuredFormatError::Corrupt)?;
        let key = self.request.key(&self.stream.namespace)?;
        let identity = DeterministicKeyTree::new(&self.stream.id, key, head.revision);
        Ok(Some(MeasuredPublication {
            manifest,
            digest: hash(&bytes),
            bytes,
            result_digest: Some(result_digest),
            fact_id: head.fact_id,
            event_id: billing_id(&identity, "repair-event", ""),
            opening_id: billing_id(&identity, "repair-opening", ""),
        }))
    }
}
