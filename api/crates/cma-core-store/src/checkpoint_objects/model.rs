//! Stored checkpoint archive manifests and their indexes.

use cma_types::operation_keys::DeterministicKeyTree;
use layer3_adapter::hosted::MAX_CHECKPOINT_ARCHIVE_BYTES;
use layer3_adapter::{AdapterError, Result as AdapterResult};
use mongodb::bson::{doc, DateTime, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::model_rules::{
    checkpoint_archive_capture_valid, checkpoint_archive_digest_and_size_valid,
    checkpoint_archive_manifest_admitted, checkpoint_archive_manifest_identity_valid,
    checkpoint_archive_object_key, checkpoint_archive_published_lookup,
    checkpoint_archive_reference_digest, checkpoint_archive_sandbox_id_valid,
    checkpoint_archive_storage_key_matches, CHECKPOINT_ARCHIVE_DELETING,
    CHECKPOINT_ARCHIVE_PUBLISHED, CHECKPOINT_ARCHIVE_UPLOADING,
};
use crate::checkpoint_storage::checkpoint_object_key;

pub const SHARED_RECEIPT_STATE: &str = "shared_receipt";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ArchiveState {
    Uploading = CHECKPOINT_ARCHIVE_UPLOADING,
    Published = CHECKPOINT_ARCHIVE_PUBLISHED,
    Deleting = CHECKPOINT_ARCHIVE_DELETING,
}

/// Persisted capture authority for a staged offline export. A successor claim
/// uses a new object key so deletion of an abandoned stage cannot erase it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotExportOrigin {
    pub capture_epoch: u64,
    pub claim_fence: u64,
}

impl SnapshotExportOrigin {
    // formal: core — Qualify the original capture coordinates before deriving the existing stage key. | checkpoint_objects::model_rules::checkpoint_archive_capture_valid
    pub fn stage_id(self, sandbox_id: &str) -> AdapterResult<String> {
        if !checkpoint_archive_capture_valid(self.capture_epoch, self.claim_fence) {
            return Err(rejected("snapshot export capture authority is invalid"));
        }
        let capture_id = format!("{sandbox_id}-checkpoint-{}", self.capture_epoch);
        let key = DeterministicKeyTree::new(sandbox_id, capture_id, self.claim_fence)
            .supervisor_operation_key("offline_snapshot_export.archive_stage");
        Ok(format!("cpa_{}", &key.as_str()[..32]))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestDoc {
    #[serde(rename = "_id")]
    pub id: String,
    pub document_schema_version: i64,
    pub sandbox_id: String,
    pub object_reference: String,
    pub sha256: String,
    pub size_bytes: i64,
    pub object_key: String,
    pub state: ArchiveState,
    pub upload_confirmed: bool,
    pub cleanup_after: DateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_export: Option<SnapshotExportOrigin>,
}

// formal: core — Keep the historical byte-level Sandbox grammar and typed rejection. | checkpoint_objects::model_rules::checkpoint_archive_sandbox_id_valid
pub fn validate_sandbox_id(sandbox_id: &str) -> AdapterResult<()> {
    if checkpoint_archive_sandbox_id_valid(sandbox_id.as_bytes()) {
        Ok(())
    } else {
        Err(rejected("checkpoint archive sandbox identity is invalid"))
    }
}

// formal: core — Reject references outside the historical byte grammar. | checkpoint_objects::model_rules::checkpoint_archive_reference_digest
pub fn validate_reference(reference: &str) -> AdapterResult<()> {
    checkpoint_archive_reference_digest(reference.as_bytes())
        .map(|_| ())
        .ok_or_else(|| rejected("checkpoint archive reference is invalid"))
}

// formal: core — Compare the retained reference and digest over the archive storage bound. | checkpoint_objects::model_rules::checkpoint_archive_digest_and_size_valid
pub fn valid_archive_identity(reference: &str, sha256: &str, size_bytes: u64) -> bool {
    checkpoint_archive_digest_and_size_valid(
        reference.as_bytes(),
        sha256.as_bytes(),
        size_bytes,
        MAX_CHECKPOINT_ARCHIVE_BYTES,
    )
}

// formal: core — Format the existing owner digest before composing the checked object key. | checkpoint_objects::model_rules::checkpoint_archive_object_key
pub fn object_key(sandbox_id: &str, id: &str) -> String {
    let owner_digest = format!("{:x}", Sha256::digest(sandbox_id.as_bytes()));
    checkpoint_archive_object_key(&owner_digest, id)
}

// formal: core — Refuse the wrong manifest identity before resolving its stage and require a valid lifecycle and payload. | BSON and stage-key derivation | The identity check precedes the proved manifest admission. | checkpoint_objects::model_rules::checkpoint_archive_manifest_admitted
pub fn read_manifest(document: Document) -> AdapterResult<ManifestDoc> {
    let manifest: ManifestDoc = mongodb::bson::deserialize_from_document(document)
        .map_err(|_| unavailable("checkpoint archive metadata is corrupt"))?;
    if !checkpoint_archive_manifest_identity_valid(
        manifest.document_schema_version,
        manifest.sandbox_id.as_bytes(),
        manifest.id.as_bytes(),
    ) {
        return Err(unavailable("checkpoint archive metadata is corrupt"));
    }
    let valid = checkpoint_archive_manifest_admitted(
        valid_stage_identity(&manifest),
        manifest.state as u8,
        manifest.upload_confirmed,
        manifest.cleanup_after.timestamp_millis(),
        manifest.object_reference.as_bytes(),
        manifest.sha256.as_bytes(),
        manifest.size_bytes,
        MAX_CHECKPOINT_ARCHIVE_BYTES,
    );
    if valid {
        Ok(manifest)
    } else {
        Err(unavailable("checkpoint archive metadata is corrupt"))
    }
}

// formal: core — Compare observed identity with the original derived stage and storage keys. | checkpoint_objects::model_rules::checkpoint_archive_storage_key_matches
fn valid_stage_identity(manifest: &ManifestDoc) -> bool {
    let key = object_key(&manifest.sandbox_id, &manifest.id);
    let versioned_key = checkpoint_object_key(key.clone(), manifest.size_bytes as u64);
    let derived = manifest
        .snapshot_export
        .map(|origin| origin.stage_id(&manifest.sandbox_id).ok());
    checkpoint_archive_storage_key_matches(
        &manifest.object_key,
        &manifest.id,
        &key,
        &versioned_key,
        derived.as_ref().map(|id| id.as_deref()),
    )
}

// formal: core — Query the exact published identity and apply the historical strict reader. | checkpoint_objects::model_rules::checkpoint_archive_published_lookup
pub async fn find_manifest(
    manifests: &Collection<Document>,
    sandbox_id: &str,
    object_reference: &str,
) -> AdapterResult<Option<ManifestDoc>> {
    let filter = checkpoint_archive_published_lookup(sandbox_id, object_reference);
    manifests
        .find_one(doc! {
            "sandbox_id": filter.sandbox_id,
            "object_reference": filter.object_reference,
            "state": filter.state,
        })
        .await
        .map_err(|_| unavailable("checkpoint archive manifest lookup failed"))?
        .map(read_manifest)
        .transpose()
}

// formal: no decision — Construct the three historical indexes with their exact keys and options.
pub fn manifest_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1, "object_reference": 1 })
            .options(
                IndexOptions::builder()
                    .name("checkpoint_objects_published_identity".to_owned())
                    .unique(true)
                    .partial_filter_expression(doc! { "state": "published" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "state": 1, "cleanup_after": 1, "_id": 1 })
            .build(),
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1, "_id": 1 })
            .build(),
    ]
}

// formal: no decision — Preserve the existing typed adapter refusal and text.
pub(super) fn rejected(message: &'static str) -> AdapterError {
    AdapterError::Rejected(message.into())
}

// formal: no decision — Preserve the existing typed adapter failure and text.
pub(super) fn unavailable(message: &'static str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}
