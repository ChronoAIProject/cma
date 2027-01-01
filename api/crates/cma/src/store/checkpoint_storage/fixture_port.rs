//! Checkpoint fixtures can stage archive bytes for MongoDB cleanup tests.
use std::time::Duration;

pub(crate) use cma_core_store::checkpoint_storage::checkpoint_object_key;
use cma_core_store::checkpoint_storage::{
    retired_checkpoint_storage_error, CheckpointBlobStore as RetiredBlobPort,
    RetiredCheckpointStorage as RetiredBlobStore,
};
use layer3_adapter::hosted::{CheckpointArchiveDownload, CheckpointArchiveUpload};
use layer3_adapter::{AdapterError, Result};

#[path = "memory.rs"]
mod memory;
pub(crate) use memory::test_storage;

pub(crate) const UPLOAD_LIFETIME: Duration = Duration::from_secs(1_200);

#[async_trait::async_trait]
pub(crate) trait CheckpointBlobStore: Send + Sync {
    async fn upload(&self, key: &str, archive: CheckpointArchiveUpload) -> Result<()>;
    async fn download(
        &self,
        key: &str,
        reference: &str,
        sha256: &str,
        size: u64,
    ) -> Result<CheckpointArchiveDownload>;
    async fn delete(&self, key: &str) -> Result<()>;

    async fn finalize_delete(&self, key: &str) -> Result<bool> {
        self.delete(key).await?;
        Ok(false)
    }
}

pub(crate) struct RetiredCheckpointStorage;

#[async_trait::async_trait]
impl CheckpointBlobStore for RetiredCheckpointStorage {
    async fn upload(&self, _key: &str, _archive: CheckpointArchiveUpload) -> Result<()> {
        Err(retired_checkpoint_storage_error())
    }

    async fn download(
        &self,
        key: &str,
        reference: &str,
        sha256: &str,
        size: u64,
    ) -> Result<CheckpointArchiveDownload> {
        RetiredBlobPort::download(&RetiredBlobStore, key, reference, sha256, size).await
    }

    async fn delete(&self, key: &str) -> Result<()> {
        RetiredBlobPort::delete(&RetiredBlobStore, key).await
    }
}

fn unavailable(message: &'static str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}

fn rejected(message: &'static str) -> AdapterError {
    AdapterError::Rejected(message.into())
}
