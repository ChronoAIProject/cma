//! BSON representation of the legacy Agent log integrity checkpoint.

use cma_kit_mongo::{signed, unsigned};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogCheckpoint};
use mongodb::{
    bson::{doc, Binary, Bson, Document},
    Collection,
};

pub const INTEGRITY_FIELD: &str = "agent_log_integrity_v1";
use super::legacy_integrity_rules::{
    after_head, encoded_byte_count, integrity_hash, quarantine_write, HashRefusal, StoredHash,
};
pub use super::legacy_integrity_rules::{LegacyQuarantine, QUARANTINE_FIELD};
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
    // formal: blocked — Serialize the original signed BSON fields and checkpoint in order. | BSON and Serde | The boundary case compares every encoded field. | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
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

// formal: core — Decode the versioned record in the original refusal order. | BSON and domain checkpoint | Decode the fields in order and convert the byte count through the checked rule. | agent_log_storage::legacy_integrity_rules::encoded_byte_count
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
    let encoded_bytes = encoded_byte_count(
        unsigned(
            i64_value(block, "encoded_bytes")?,
            "agent log integrity encoded bytes",
        )
        .map_err(SandboxStoreError::Corrupt)?,
    )
    .ok_or_else(|| SandboxStoreError::Corrupt("agent log integrity bytes exceed usize".into()))?;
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

// formal: blocked — Read the signed 64-bit BSON field and preserve the driver error text. | BSON | The boundary case checks the width and the error text. | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
fn i64_value(document: &Document, field: &str) -> Result<i64, SandboxStoreError> {
    document
        .get_i64(field)
        .map_err(|error| SandboxStoreError::Corrupt(format!("{field}: {error}")))
}

// formal: core — Read a complete generic digest or report why the field is none. | BSON boundary | Name the field in the error of each refusal. | agent_log_storage::legacy_integrity_rules::integrity_hash
fn hash_value(
    document: &Document,
    field: &str,
) -> Result<[u8; INTEGRITY_HASH_BYTES], SandboxStoreError> {
    let hash = integrity_hash(stored_hash(document.get(field))).map_err(|refusal| {
        SandboxStoreError::Corrupt(match refusal {
            HashRefusal::Missing => format!("missing integrity field {field}"),
            HashRefusal::NotBinary => format!("integrity field {field} is not binary"),
            HashRefusal::Shape => format!("integrity field {field} has invalid length"),
        })
    })?;
    let mut output = [0_u8; INTEGRITY_HASH_BYTES];
    output.copy_from_slice(hash);
    Ok(output)
}

// formal: blocked — Name the stored hash by its BSON type and subtype. | BSON value type | Decided by integrity_hash from this view. | agent_log_bson_views::a_stored_hash_keeps_its_type_subtype_and_bytes
#[doc(hidden)]
pub fn stored_hash(stored: Option<&Bson>) -> StoredHash<'_> {
    match stored {
        None => StoredHash::Missing,
        Some(Bson::Binary(binary)) => StoredHash::Binary {
            generic: binary.subtype == mongodb::bson::spec::BinarySubtype::Generic,
            bytes: &binary.bytes,
        },
        Some(_) => StoredHash::Other,
    }
}

// formal: blocked — Decode and validate the retained domain checkpoint. | BSON and domain checkpoint | The domain checkpoint validates itself. | agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
pub fn parse_semantic(document: &Document) -> Result<AgentLogCheckpoint, SandboxStoreError> {
    let checkpoint: AgentLogCheckpoint = mongodb::bson::deserialize_from_document(document.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    checkpoint.validate()?;
    Ok(checkpoint)
}

/// Match only later rows for a captured nonempty log. An empty log must
/// establish absence of every row belonging to the Agent.
// formal: core — Encode the identity and optional strict BSON bound. | BSON | Encode the resolved query fields. | agent_log_storage::legacy_integrity_rules::after_head
pub fn legacy_after_head_filter(agent_id: &str, head: Option<i64>) -> Document {
    encode_after_head(after_head(agent_id, head))
}

pub(super) fn encode_after_head(plan: super::legacy_integrity_rules::AfterHead<'_>) -> Document {
    let (identity, agent_id) = plan.identity;
    let mut filter = doc! { identity: agent_id };
    if let Some((field, comparison, head)) = plan.sequence {
        filter.insert(field, doc! { comparison: head });
    }
    filter
}

/// Persist invalidation for the observed incarnation outside the failed transaction.
// formal: core — Use the original monotonic fence and majority write. | MongoDB driver | Encode the exact filter and payload. | agent_log_storage::legacy_integrity_rules::quarantine_write
pub async fn write_legacy_quarantine(
    agents: &Collection<Document>,
    observed: LegacyQuarantine<'_>,
) -> mongodb::error::Result<mongodb::results::UpdateResult> {
    let plan = quarantine_write(observed);
    let (id_field, id) = plan.identity;
    let (key_field, key) = plan.creation_key;
    let (fingerprint_field, fingerprint) = plan.creation_fingerprint;
    let (time_field, time) = plan.created_at;
    let (workspace_field, workspace) = plan.workspace;
    let (head_field, comparison, minimum_head) = plan.minimum_head;
    let filter = doc! {
        id_field: id,
        key_field: key,
        fingerprint_field: fingerprint,
        time_field: time,
        workspace_field: workspace,
        head_field: { comparison: minimum_head },
    };
    let (format_field, format) = plan.format;
    let (reason_field, reason) = plan.reason;
    let (observed_field, observed_head) = plan.observed;
    agents
        .update_one(
            filter,
            doc! { (plan.update): {
                (plan.quarantine): {
                    format_field: format,
                    reason_field: reason,
                    observed_field: observed_head,
                }
            }},
        )
        .write_concern(mongodb::options::WriteConcern::majority())
        .await
}
