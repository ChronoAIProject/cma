use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, spec::BinarySubtype, Binary, Document};
use serde::{Deserialize, Serialize};

use super::{codec_rules as rules, corrupt, digest, MAX_BYTES};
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
    // formal: core — Decode the exact active head shape. | BSON | Read the planned Int64 fields and validate the decoded head. | agent_log_segments::codec_rules::head_integer_fields
    pub fn read(document: Document) -> Result<Self, SandboxStoreError> {
        require_int64(&document, rules::head_integer_fields())?;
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

// formal: core — Match a predecessor claim with the digest of a seal. | BSON | Compare the original binary values with their subtypes. | agent_log_segments::codec_rules::seal_predecessor_matches
fn claims_seal(claim: Option<&Binary>, digest: &Binary) -> bool {
    rules::seal_predecessor_matches(claim, digest, <Binary as PartialEq>::eq)
}

impl Seal {
    // formal: core — Render the retained seal identity. | Rust formatter | Use the identity components in their stored order and the original signed decimal width. | rules::seal_identity_parts
    pub fn identity(agent: &str, incarnation: &str, ordinal: i64) -> String {
        let (agent, incarnation, ordinal) = seal_identity_parts(agent, incarnation, ordinal);
        format!("{agent}:{incarnation}:{ordinal:020}")
    }

    // formal: core — Decode the exact retained seal below the physical byte ceiling. | BSON | Check the planned Int64 fields and serialized width before decoding and validating. | agent_log_segments::codec_rules::seal_encoded_size_fits
    pub fn read(document: Document) -> Result<Self, SandboxStoreError> {
        require_int64(&document, rules::seal_integer_fields())?;
        let encoded_size = bson::serialize_to_vec(&document)
            .map_err(|_| corrupt())?
            .len();
        if !rules::seal_encoded_size_fits(encoded_size) {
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

    // formal: core — Encode the original retained seal digest. | SHA-256 | Project the original fields and hash the proved ordered inputs. | agent_log_segments::codec_rules::seal_digest_input
    pub fn digest(&self) -> Binary {
        let (domain, parts) = rules::seal_digest_input(rules::SealDigestInput {
            id: &self.id,
            agent: &self.agent_id,
            incarnation: &self.incarnation,
            format: self.format_version,
            ordinal: self.ordinal,
            first: self.start_seq,
            last: self.end_seq,
            entries: self.entry_count,
            bytes: self.encoded_bytes,
            prefix_count: self.prefix_count,
            prefix_bytes: self.prefix_bytes,
            previous: self
                .previous_seal
                .as_ref()
                .map(|value| value.bytes.as_slice()),
            leaves: &self.leaf_digests.bytes,
            digest_version: &self.digest_version,
            operation: &self.sealing_operation,
            source_format: &self.source_format,
            storage_kind: &self.storage_kind,
        });
        let output = digest::hash_parts(domain, parts);
        digest::binary(output.to_vec())
    }

    // formal: core — Require the exact predecessor seal in a contiguous chain. | BSON and store error | Pass both ends and compare the predecessor claim only for a contiguous pair. | rules::segment_link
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
            claims_seal(self.previous_seal.as_ref(), &previous.seal_digest)
        }) {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: core — Require the exact predecessor when the head follows this seal. | BSON and store error | Pass both ends and compare the predecessor claim only for a contiguous pair. | rules::segment_link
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
            claims_seal(head.previous_seal.as_ref(), &self.seal_digest)
        }) {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: core — Keep the closing coordinates of the original seal. | BSON-derived seal type | Project its existing end fields. | agent_log_segments::codec_rules::stored_segment_end
    fn end(&self) -> SegmentEnd<'_> {
        rules::stored_segment_end(
            &self.agent_id,
            &self.incarnation,
            self.ordinal,
            self.end_seq,
            self.prefix_bytes,
        )
    }
}

// formal: core — Require exact BSON Int64 fields before decoding. | BSON | Observe the type and value of each requested field. | agent_log_segments::codec_rules::exact_integer_fields
pub(super) fn require_int64<const N: usize>(
    document: &Document,
    fields: [&str; N],
) -> Result<(), SandboxStoreError> {
    let values = fields.map(|field| document.get_i64(field).ok());
    if rules::exact_integer_fields(&values) {
        Ok(())
    } else {
        Err(corrupt())
    }
}
