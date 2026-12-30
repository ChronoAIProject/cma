//! BSON representation of the legacy Agent log integrity checkpoint.

use cma_kit_mongo::{signed, unsigned};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogCheckpoint};
use mongodb::{
    bson::{doc, Binary, Bson, Document},
    Collection,
};

pub const INTEGRITY_FIELD: &str = "agent_log_integrity_v1";
pub const QUARANTINE_FIELD: &str = "agent_log_integrity_quarantine_v1";
use crate::agent_log_reader_rules::supports_legacy_integrity;
pub use crate::agent_log_reader_rules::INTEGRITY_FORMAT;
pub const INTEGRITY_HASH_BYTES: usize = 32;
const SEMANTIC_FIELD: &str = "semantic_checkpoint_v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogIntegrity {
    pub head_seq: u64,
    pub entry_count: u64,
    pub encoded_bytes: usize,
    pub head_hash: [u8; INTEGRITY_HASH_BYTES],
    pub bound_agent_revision: u64,
    pub history_identity: [u8; INTEGRITY_HASH_BYTES],
    pub semantic: AgentLogCheckpoint,
}

impl LogIntegrity {
    // formal: blocked — Serialize the original signed BSON fields and checkpoint in order. | BSON and Serde | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
    pub fn to_document(&self) -> Result<Document, SandboxStoreError> {
        Ok(doc! {
            "format": INTEGRITY_FORMAT,
            "head_seq": signed(self.head_seq, "agent log integrity head sequence")
                .map_err(SandboxStoreError::Corrupt)?,
            "head_hash": Bson::Binary(Binary {
                subtype: mongodb::bson::spec::BinarySubtype::Generic,
                bytes: self.head_hash.to_vec(),
            }),
            "entry_count": signed(self.entry_count, "agent log integrity entry count")
                .map_err(SandboxStoreError::Corrupt)?,
            "encoded_bytes": signed(
                u64::try_from(self.encoded_bytes)
                    .map_err(|_| SandboxStoreError::Corrupt("encoded bytes exceed BSON range".into()))?,
                "agent log integrity encoded bytes",
            )
            .map_err(SandboxStoreError::Corrupt)?,
            "bound_agent_revision": signed(
                self.bound_agent_revision,
                "agent log integrity bound revision",
            )
            .map_err(SandboxStoreError::Corrupt)?,
            "history_identity": Bson::Binary(Binary {
                subtype: mongodb::bson::spec::BinarySubtype::Generic,
                bytes: self.history_identity.to_vec(),
            }),
            SEMANTIC_FIELD: mongodb::bson::serialize_to_document(&self.semantic)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        })
    }
}

// formal: blocked — Decode the versioned record in the original refusal order. | BSON and domain checkpoint | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
pub fn parse_integrity(document: &Document) -> Result<Option<LogIntegrity>, SandboxStoreError> {
    let Some(value) = document.get(INTEGRITY_FIELD) else {
        return Ok(None);
    };
    let block = value.as_document().ok_or_else(|| {
        SandboxStoreError::Corrupt("agent log integrity is not a document".into())
    })?;
    let format = i64_value(block, "format")?;
    if !supports_legacy_integrity(format) {
        return Ok(None);
    }
    let head_seq = unsigned(
        i64_value(block, "head_seq")?,
        "agent log integrity head sequence",
    )
    .map_err(SandboxStoreError::Corrupt)?;
    let entry_count = unsigned(
        i64_value(block, "entry_count")?,
        "agent log integrity entry count",
    )
    .map_err(SandboxStoreError::Corrupt)?;
    let encoded_bytes = usize::try_from(
        unsigned(
            i64_value(block, "encoded_bytes")?,
            "agent log integrity encoded bytes",
        )
        .map_err(SandboxStoreError::Corrupt)?,
    )
    .map_err(|_| SandboxStoreError::Corrupt("agent log integrity bytes exceed usize".into()))?;
    let bound_agent_revision = unsigned(
        i64_value(block, "bound_agent_revision")?,
        "agent log integrity bound revision",
    )
    .map_err(SandboxStoreError::Corrupt)?;
    let head_hash = hash_value(block, "head_hash")?;
    let history_identity = hash_value(block, "history_identity")?;
    let semantic = block
        .get_document(SEMANTIC_FIELD)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(parse_semantic)?;
    Ok(Some(LogIntegrity {
        head_seq,
        entry_count,
        encoded_bytes,
        head_hash,
        bound_agent_revision,
        history_identity,
        semantic,
    }))
}

// formal: blocked — Read the signed 64-bit BSON field and preserve the driver error text. | BSON | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
fn i64_value(document: &Document, field: &str) -> Result<i64, SandboxStoreError> {
    document
        .get_i64(field)
        .map_err(|error| SandboxStoreError::Corrupt(format!("{field}: {error}")))
}

// formal: core — Parse the original generic binary field or report its stored-shape error. | BSON boundary | Read the subtype and length from the BSON value. | rules::segment_digest_shape
fn hash_value(
    document: &Document,
    field: &str,
) -> Result<[u8; INTEGRITY_HASH_BYTES], SandboxStoreError> {
    let value = document
        .get(field)
        .ok_or_else(|| SandboxStoreError::Corrupt(format!("missing integrity field {field}")))?;
    let Bson::Binary(binary) = value else {
        return Err(SandboxStoreError::Corrupt(format!(
            "integrity field {field} is not binary"
        )));
    };
    if !crate::rules::segment_digest_shape(
        binary.subtype == mongodb::bson::spec::BinarySubtype::Generic,
        binary.bytes.len(),
    ) {
        return Err(SandboxStoreError::Corrupt(format!(
            "integrity field {field} has invalid length"
        )));
    }
    let mut output = [0_u8; INTEGRITY_HASH_BYTES];
    output.copy_from_slice(&binary.bytes);
    Ok(output)
}

// formal: blocked — Decode and validate the retained domain checkpoint. | BSON and domain checkpoint | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
pub fn parse_semantic(document: &Document) -> Result<AgentLogCheckpoint, SandboxStoreError> {
    let checkpoint: AgentLogCheckpoint = mongodb::bson::deserialize_from_document(document.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    checkpoint.validate()?;
    Ok(checkpoint)
}

/// Match only later rows for a captured nonempty log. An empty log must
/// establish absence of every row belonging to the Agent.
// formal: blocked — Encode the identity and optional strict BSON bound. | BSON | agent_log_strand_c::legacy_integrity_queries_keep_the_original_bounds
pub fn legacy_after_head_filter(agent_id: &str, head: Option<i64>) -> Document {
    let mut filter = doc! { "agent_id": agent_id };
    if let Some(head) = head {
        filter.insert("seq", doc! { "$gt": head });
    }
    filter
}

/// The original Agent incarnation and minimum head observed by the failed audit.
pub struct LegacyQuarantine<'a> {
    pub agent_id: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub created_at: &'a str,
    pub workspace_id: &'a str,
    pub observed_head: i64,
}

/// Persist invalidation for the observed incarnation outside the failed transaction.
// formal: blocked — Use the original monotonic fence and majority write. | MongoDB driver | quarantine_survives_a_revision_race_but_does_not_cross_incarnations
pub async fn write_legacy_quarantine(
    agents: &Collection<Document>,
    observed: LegacyQuarantine<'_>,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    let filter = doc! {
        "_id": observed.agent_id,
        "record.creation_key": observed.creation_key,
        "record.creation_fingerprint": observed.creation_fingerprint,
        "record.created_at": observed.created_at,
        "record.workspace_id": observed.workspace_id,
        "last_seq": { "$gte": observed.observed_head },
    };
    agents
        .update_one(
            filter,
            doc! { "$set": {
                QUARANTINE_FIELD: {
                    "format": INTEGRITY_FORMAT,
                    "reason": "integrity_validation_failed",
                    "observed_head": observed.observed_head,
                }
            }},
        )
        .write_concern(mongodb::options::WriteConcern::majority())
        .await
}
