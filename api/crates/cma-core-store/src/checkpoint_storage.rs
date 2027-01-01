//! Retired CMA archive boundary and pure decoding of historical object keys.
//! Production has no storage credentials, HTTP client, or object mutation authority.

#[cfg(test)]
use layer3_adapter::hosted::CheckpointArchiveUpload;
use layer3_adapter::hosted::{CheckpointArchiveDownload, MAX_CHECKPOINT_ARCHIVE_BYTES};
use layer3_adapter::{AdapterError, Result};

#[cfg(test)]
mod tests;

#[cfg(test)]
use crate::checkpoint_part_layout::PART_BYTES;
use crate::checkpoint_part_layout::{checkpoint_uses_parts, parse_checkpoint_part_size};

#[async_trait::async_trait]
pub trait CheckpointBlobStore: Send + Sync {
    #[cfg(test)]
    async fn upload(&self, key: &str, archive: CheckpointArchiveUpload) -> Result<()>;
    async fn download(
        &self,
        key: &str,
        reference: &str,
        sha256: &str,
        size: u64,
    ) -> Result<CheckpointArchiveDownload>;
    #[allow(dead_code)]
    async fn delete(&self, key: &str) -> Result<()>;

    /// True only when storage durably rejects later writes to every owned key.
    /// Observed absence alone cannot settle an uncertain upload.
    // formal: blocked — Forward the delete error or return the fixed unconfirmed result. | async trait | No choice here. A completed delete is never reported as final. | checkpoint_storage::a_retired_store_refuses_every_object_and_settles_no_delete
    async fn finalize_delete(&self, key: &str) -> Result<bool> {
        self.delete(key).await?;
        Ok(false)
    }
}

/// Keeps historical manifest decoding available without granting any blob access.
pub struct RetiredCheckpointStorage;

#[async_trait::async_trait]
impl CheckpointBlobStore for RetiredCheckpointStorage {
    #[cfg(test)]
    // formal: no decision — Return the retired storage refusal.
    async fn upload(&self, _key: &str, _archive: CheckpointArchiveUpload) -> Result<()> {
        Err(retired_checkpoint_storage_error())
    }

    // formal: blocked — Return the retired storage refusal. | async trait | No choice here. | checkpoint_storage::a_retired_store_refuses_every_object_and_settles_no_delete
    async fn download(
        &self,
        _key: &str,
        _reference: &str,
        _sha256: &str,
        _size: u64,
    ) -> Result<CheckpointArchiveDownload> {
        Err(retired_checkpoint_storage_error())
    }

    // formal: blocked — Return the retired storage refusal. | async trait | No choice here. | checkpoint_storage::a_retired_store_refuses_every_object_and_settles_no_delete
    async fn delete(&self, _key: &str) -> Result<()> {
        // Do not claim historical objects were removed or allow manifests to be pruned.
        Err(retired_checkpoint_storage_error())
    }
}

// formal: no decision — Construct the fixed unsupported error.
pub fn retired_checkpoint_storage_error() -> AdapterError {
    AdapterError::Unsupported(
        "CMA checkpoint storage is retired; Sandbox state belongs to its persistent volume".into(),
    )
}

// formal: core — Append the historical part suffix only for the proved layout threshold. | checkpoint_part_layout::checkpoint_uses_parts
pub fn checkpoint_object_key(base: String, size: u64) -> String {
    if checkpoint_uses_parts(size) {
        format!("{base}.parts-v1-{size}")
    } else {
        base
    }
}

// formal: core — Split at the final separator and apply the proved canonical decimal decoder to the suffix. | checkpoint_part_layout::parse_checkpoint_part_size
fn size_from_key(key: &str) -> Result<Option<u64>> {
    let Some((_, value)) = key.rsplit_once(".parts-v1-") else {
        return Ok(None);
    };
    parse_checkpoint_part_size(value.as_bytes(), MAX_CHECKPOINT_ARCHIVE_BYTES)
        .map(Some)
        .ok_or_else(|| rejected("checkpoint part layout is invalid"))
}

// formal: core — Return the base only after validating any observed suffix. | checkpoint_part_layout::parse_checkpoint_part_size
pub fn checkpoint_object_key_base(key: &str) -> Result<&str> {
    if size_from_key(key)?.is_some() {
        Ok(key
            .rsplit_once(".parts-v1-")
            .expect("validated part layout")
            .0)
    } else {
        Ok(key)
    }
}

// formal: no decision — Construct the checkpoint layout refusal.
fn rejected(message: &'static str) -> AdapterError {
    AdapterError::Rejected(message.into())
}
