//! Durable, sandbox-confined authority for whole-home checkpoint archives.

use std::sync::Arc;

use layer2_core::StoreError;
use layer3_adapter::hosted::{
    CheckpointArchiveDownload, CheckpointArchiveReceipt, CheckpointArchiveStore,
    CheckpointArchiveUpload,
};
use layer3_adapter::{AdapterError, Result as AdapterResult};
use mongodb::bson::Document;
use mongodb::{Client, Collection};

use super::checkpoint_storage::CheckpointBlobStore;
use super::durability::majority_collection;

use cma_core_store::checkpoint_objects::{
    cleanup::{CheckpointCleanup, CheckpointObjects},
    download::published_archive,
    model,
    purge::CheckpointArchiveRows,
    tombstones::checkpoint_tombstone_index,
};
#[cfg(test)]
#[path = "checkpoint_objects/model_fixtures.rs"]
mod model_fixtures;

use model::{manifest_indexes, validate_sandbox_id};

const MANIFESTS: &str = "checkpoint_objects";
const GATES: &str = "checkpoint_archive_gates";
const TOMBSTONES: &str = "checkpoint_archive_tombstones";

/// Mongo-backed archive authority shared by all sandbox-confined views.
#[derive(Clone)]
pub struct MongoCheckpointObjectStore {
    manifests: Collection<Document>,
    gates: Collection<Document>,
    #[allow(dead_code)]
    tombstones: Collection<Document>,
    #[allow(dead_code)]
    sandboxes: Collection<Document>,
    objects: Arc<dyn CheckpointBlobStore>,
    client: Client,
}

impl MongoCheckpointObjectStore {
    #[cfg(test)]
    pub(crate) async fn open(client: &Client, database_name: &str) -> Result<Self, StoreError> {
        Self::open_with_storage(
            client,
            database_name,
            super::checkpoint_storage::test_storage(database_name),
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn open_with_storage(
        client: &Client,
        database_name: &str,
        objects: Arc<dyn CheckpointBlobStore>,
    ) -> Result<Self, StoreError> {
        let database = client.database(database_name);
        Self::prepare_schema(&database).await?;
        Ok(Self::handles(client, database_name, objects))
    }

    pub(in crate::store) async fn prepare_schema(
        database: &mongodb::Database,
    ) -> Result<(), StoreError> {
        super::schema::ensure_collections(database, &[MANIFESTS, GATES, TOMBSTONES]).await?;

        let manifests = majority_collection::<Document>(database, MANIFESTS);
        super::schema::startup_indexes(&manifests, manifest_indexes())
            .await
            .map_err(|_| {
                StoreError::Unavailable("checkpoint archive indexes are not usable".into())
            })?;
        let tombstones = majority_collection::<Document>(database, TOMBSTONES);
        super::schema::startup_indexes(&tombstones, [checkpoint_tombstone_index()])
            .await
            .map_err(|_| {
                StoreError::Unavailable(
                    "checkpoint cleanup tombstone indexes are not usable".into(),
                )
            })?;

        Ok(())
    }

    pub(in crate::store) fn handles(
        client: &Client,
        database_name: &str,
        objects: Arc<dyn CheckpointBlobStore>,
    ) -> Self {
        let database = client.database(database_name);
        Self {
            manifests: majority_collection(&database, MANIFESTS),
            gates: majority_collection(&database, GATES),
            tombstones: majority_collection(&database, TOMBSTONES),
            sandboxes: majority_collection(&database, super::sandbox_mongo::SANDBOXES),
            objects,
            client: client.clone(),
        }
    }

    pub(in crate::store) fn with_client(&self, client: &Client) -> Self {
        Self::handles(
            client,
            &self.manifests.namespace().db,
            Arc::clone(&self.objects),
        )
    }

    pub(super) fn manifests(&self) -> &Collection<Document> {
        &self.manifests
    }

    pub(super) fn for_sandbox(
        &self,
        sandbox_id: &str,
    ) -> AdapterResult<Arc<dyn CheckpointArchiveStore>> {
        validate_sandbox_id(sandbox_id)?;
        Ok(Arc::new(SandboxCheckpointArchiveStore {
            store: self.clone(),
            sandbox_id: sandbox_id.to_owned(),
        }))
    }

    /// Retire one sandbox and delete its external objects and durable upload stages.
    #[allow(dead_code)]
    pub async fn purge_sandbox(&self, sandbox_id: &str) -> AdapterResult<()> {
        self.cleanup().purge_sandbox(sandbox_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn cleanup_due(&self, now: std::time::SystemTime) -> AdapterResult<usize> {
        self.cleanup().run(now).await
    }

    // formal: no decision — Bind the collections, the Sandbox reader and the object storage of the application.
    pub(in crate::store) fn cleanup(&self) -> CheckpointCleanup<'_, Self> {
        CheckpointCleanup {
            client: &self.client,
            rows: CheckpointArchiveRows {
                database: self.client.database(&self.sandboxes.namespace().db),
                manifests: &self.manifests,
                gates: &self.gates,
                tombstones: &self.tombstones,
                sandboxes: &self.sandboxes,
                read_sandbox: super::sandboxes::read_sandbox,
            },
            objects: self,
        }
    }
}

impl CheckpointObjects for MongoCheckpointObjectStore {
    // formal: no decision — Ask the configured object storage.
    async fn finalize_delete(&self, key: &str) -> AdapterResult<bool> {
        self.objects.finalize_delete(key).await
    }
}

#[derive(Clone)]
struct SandboxCheckpointArchiveStore {
    store: MongoCheckpointObjectStore,
    sandbox_id: String,
}

#[async_trait::async_trait]
impl CheckpointArchiveStore for SandboxCheckpointArchiveStore {
    async fn upload(&self, _: CheckpointArchiveUpload) -> AdapterResult<CheckpointArchiveReceipt> {
        Err(rejected("historical archive access is read-only"))
    }

    async fn download(&self, object_reference: &str) -> AdapterResult<CheckpointArchiveDownload> {
        let archive =
            published_archive(&self.store.manifests, &self.sandbox_id, object_reference).await?;
        self.store
            .objects
            .download(
                &archive.object_key,
                object_reference,
                &archive.sha256,
                archive.size_bytes,
            )
            .await
    }
}

#[cfg(test)]
fn unavailable(message: &'static str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}

fn rejected(message: &'static str) -> AdapterError {
    AdapterError::Rejected(message.into())
}

#[cfg(test)]
#[path = "checkpoint_objects/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "checkpoint_objects/mongo_integration_tests.rs"]
mod mongo_integration_tests;
