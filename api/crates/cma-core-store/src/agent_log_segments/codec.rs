use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, spec::BinarySubtype, Binary, Document};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{corrupt, digest, MAX_BYTES, MAX_SEAL_BYTES};
use crate::rules::{
    check_leaf_bytes, head_record, retained_text, seal_identity_parts, seal_record, segment_link,
    HeadRecord, SealRecord, SegmentEnd, SegmentRecord, SegmentStart,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    #[serde(rename = "_id")]
    pub agent_id: String,
    pub format_version: i64,
    pub incarnation: String,
    pub revision: i64,
    pub active_ordinal: i64,
    pub active_start_seq: i64,
    pub last_seq: i64,
    pub active_count: i64,
    pub active_bytes: i64,
    #[serde(deserialize_with = "super::required_nullable")]
    pub previous_seal: Option<Binary>,
    pub lifetime_count: i64,
    pub lifetime_bytes: i64,
    pub projection_format: i64,
    pub evidence_generation: String,
    pub projection_through: i64,
    pub migration_id: String,
    pub required_reader: String,
}

impl Head {
    pub fn read(document: Document) -> Result<Self, SandboxStoreError> {
        require_int64(
            &document,
            &[
                "format_version",
                "revision",
                "active_ordinal",
                "active_start_seq",
                "last_seq",
                "active_count",
                "active_bytes",
                "lifetime_count",
                "lifetime_bytes",
                "projection_format",
                "projection_through",
            ],
        )?;
        let head: Self = bson::deserialize_from_document(document).map_err(|_| corrupt())?;
        head.validate()?;
        Ok(head)
    }

    // formal: core — Validate the decoded active segment head. | BSON and wire types | Supply the stored scalar fields and predecessor digest observation. | rules::head_record
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        head_record(
            HeadRecord {
                segment: SegmentRecord {
                    format: self.format_version,
                    agent_bytes: self.agent_id.len(),
                    incarnation: self.incarnation.as_bytes(),
                    ordinal: self.active_ordinal,
                    first: self.active_start_seq,
                    last: self.last_seq,
                    entries: self.active_count,
                    bytes: self.active_bytes,
                    total_entries: self.lifetime_count,
                    total_bytes: self.lifetime_bytes,
                    predecessor: self.previous_seal.as_ref().map(digest::valid_digest),
                },
                revision: self.revision,
                projection_format: self.projection_format,
                evidence_generation_bytes: self.evidence_generation.len(),
                projection_through: self.projection_through,
                migration: &self.migration_id,
                reader: &self.required_reader,
            },
            MAX_BYTES,
        )
        .map_err(|()| corrupt())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seal {
    #[serde(rename = "_id")]
    pub id: String,
    pub format_version: i64,
    pub agent_id: String,
    pub incarnation: String,
    pub ordinal: i64,
    pub start_seq: i64,
    pub end_seq: i64,
    pub entry_count: i64,
    pub encoded_bytes: i64,
    #[serde(deserialize_with = "super::required_nullable")]
    pub previous_seal: Option<Binary>,
    pub prefix_count: i64,
    pub prefix_bytes: i64,
    pub leaf_digests: Binary,
    pub seal_digest: Binary,
    pub digest_version: String,
    pub sealing_operation: String,
    pub source_format: String,
    pub storage_kind: String,
}

impl Seal {
    // formal: core — Render the retained seal identity. | Rust formatter | Use the identity components in their stored order and the original signed decimal width. | rules::seal_identity_parts
    pub fn identity(agent: &str, incarnation: &str, ordinal: i64) -> String {
        let (agent, incarnation, ordinal) = seal_identity_parts(agent, incarnation, ordinal);
        format!("{agent}:{incarnation}:{ordinal:020}")
    }

    pub fn read(document: Document) -> Result<Self, SandboxStoreError> {
        require_int64(
            &document,
            &[
                "format_version",
                "ordinal",
                "start_seq",
                "end_seq",
                "entry_count",
                "encoded_bytes",
                "prefix_count",
                "prefix_bytes",
            ],
        )?;
        if bson::serialize_to_vec(&document)
            .map_err(|_| corrupt())?
            .len()
            >= MAX_SEAL_BYTES
        {
            return Err(corrupt());
        }
        let seal: Self = bson::deserialize_from_document(document).map_err(|_| corrupt())?;
        seal.validate()?;
        Ok(seal)
    }

    // formal: core — Validate the decoded retained seal and its identity. | BSON, formatter and digest boundary | Compare the stored binary payload with the computed seal after the metadata is validated. | rules::seal_record
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        seal_record(
            SealRecord {
                segment: SegmentRecord {
                    format: self.format_version,
                    agent_bytes: self.agent_id.len(),
                    incarnation: self.incarnation.as_bytes(),
                    ordinal: self.ordinal,
                    first: self.start_seq,
                    last: self.end_seq,
                    entries: self.entry_count,
                    bytes: self.encoded_bytes,
                    total_entries: self.prefix_count,
                    total_bytes: self.prefix_bytes,
                    predecessor: self.previous_seal.as_ref().map(digest::valid_digest),
                },
                generic_leaves: self.leaf_digests.subtype == BinarySubtype::Generic,
                leaf_bytes: self.leaf_digests.bytes.len(),
                digest_version: &self.digest_version,
                storage_kind: &self.storage_kind,
                source_format: &self.source_format,
                operation_bytes: self.sealing_operation.len(),
            },
            MAX_BYTES,
        )
        .map_err(|()| corrupt())?;
        let identity = Self::identity(&self.agent_id, &self.incarnation, self.ordinal);
        retained_text(Some(&self.id), &identity).map_err(|()| corrupt())?;
        let computed = self.digest();
        if !digest::valid_digest(&self.seal_digest) {
            return Err(corrupt());
        }
        check_leaf_bytes(&computed.bytes, 0, &self.seal_digest.bytes).map_err(|()| corrupt())
    }

    pub fn digest(&self) -> Binary {
        let mut hash = Sha256::new();
        hash.update(b"cma.agent-log.seal.sha256_raw_bson_v1\0");
        for field in [&self.id, &self.agent_id, &self.incarnation] {
            digest::field(&mut hash, field.as_bytes());
        }
        for n in [
            self.format_version,
            self.ordinal,
            self.start_seq,
            self.end_seq,
            self.entry_count,
            self.encoded_bytes,
            self.prefix_count,
            self.prefix_bytes,
        ] {
            hash.update(n.to_be_bytes());
        }
        digest::field(
            &mut hash,
            self.previous_seal.as_ref().map_or(&[], |v| &v.bytes),
        );
        digest::field(&mut hash, &self.leaf_digests.bytes);
        for field in [
            &self.digest_version,
            &self.sealing_operation,
            &self.source_format,
            &self.storage_kind,
        ] {
            digest::field(&mut hash, field.as_bytes());
        }
        digest::binary(hash.finalize().to_vec())
    }

    pub fn follows(&self, previous: &Self) -> Result<(), SandboxStoreError> {
        let next = SegmentStart {
            agent: &self.agent_id,
            incarnation: &self.incarnation,
            ordinal: self.ordinal,
            first_sequence: self.start_seq,
            segment_bytes: self.encoded_bytes,
            prefix_bytes: self.prefix_bytes,
        };
        if !segment_link(previous.end(), next, || {
            self.previous_seal.as_ref() == Some(&previous.seal_digest)
        }) {
            return Err(corrupt());
        }
        Ok(())
    }

    pub fn precedes(&self, head: &Head) -> Result<(), SandboxStoreError> {
        let next = SegmentStart {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            ordinal: head.active_ordinal,
            first_sequence: head.active_start_seq,
            segment_bytes: head.active_bytes,
            prefix_bytes: head.lifetime_bytes,
        };
        if !segment_link(self.end(), next, || {
            head.previous_seal.as_ref() == Some(&self.seal_digest)
        }) {
            return Err(corrupt());
        }
        Ok(())
    }

    fn end(&self) -> SegmentEnd<'_> {
        SegmentEnd {
            agent: &self.agent_id,
            incarnation: &self.incarnation,
            ordinal: self.ordinal,
            last_sequence: self.end_seq,
            prefix_bytes: self.prefix_bytes,
        }
    }
}

fn require_int64(document: &Document, fields: &[&str]) -> Result<(), SandboxStoreError> {
    if fields.iter().any(|field| document.get_i64(field).is_err()) {
        return Err(corrupt());
    }
    Ok(())
}
