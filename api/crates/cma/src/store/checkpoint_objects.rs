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
use super::schema::initialize_collections;

mod download;
mod model;
mod publication;
mod purge;
mod retention;
mod tombstones;
mod upload;

use model::{
    ensure_indexes, validate_sandbox_id, SnapshotExportOrigin, GATES, MANIFESTS, TOMBSTONES,
};
pub(super) use retention::{prune_evicted, RetentionError};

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

    pub(crate) async fn open_with_storage(
        client: &Client,
        database_name: &str,
        objects: Arc<dyn CheckpointBlobStore>,
    ) -> Result<Self, StoreError> {
        let database = client.database(database_name);
        initialize_collections(&database, &[MANIFESTS, GATES, TOMBSTONES]).await?;

        let manifests = majority_collection(&database, MANIFESTS);
        ensure_indexes(&manifests).await?;
        let tombstones = majority_collection(&database, TOMBSTONES);
        tombstones::ensure_indexes(&tombstones).await?;

        Ok(Self::handles(client, database_name, objects))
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

    pub(crate) fn for_snapshot_export(
        &self,
        sandbox_id: &str,
        capture_epoch: u64,
        claim_fence: u64,
    ) -> AdapterResult<Arc<dyn CheckpointArchiveStore>> {
        validate_sandbox_id(sandbox_id)?;
        if capture_epoch == 0 || claim_fence == 0 {
            return Err(rejected("snapshot export capture authority is invalid"));
        }
        Ok(Arc::new(SandboxCheckpointArchiveStore {
            store: self.clone(),
            sandbox_id: sandbox_id.to_owned(),
            scope: ArchiveUploadScope::Snapshot(SnapshotExportOrigin {
                capture_epoch,
                claim_fence,
            }),
        }))
    }

    pub(super) fn for_sandbox(
        &self,
        sandbox_id: &str,
    ) -> AdapterResult<Arc<dyn CheckpointArchiveStore>> {
        validate_sandbox_id(sandbox_id)?;
        Ok(Arc::new(SandboxCheckpointArchiveStore {
            store: self.clone(),
            sandbox_id: sandbox_id.to_owned(),
            scope: ArchiveUploadScope::Historical,
        }))
    }

    /// Retire one sandbox and delete its external objects and durable upload stages.
    ///
    /// Work is deliberately bounded. `Unavailable` after partial progress asks the
    /// lifecycle worker to retry; each retry continues idempotently.
    #[allow(dead_code)]
    pub async fn purge_sandbox(&self, sandbox_id: &str) -> AdapterResult<()> {
        validate_sandbox_id(sandbox_id)?;
        purge::purge_sandbox(self, sandbox_id).await
    }

    #[allow(dead_code)]
    pub(crate) async fn cleanup_due(&self, now: std::time::SystemTime) -> AdapterResult<usize> {
        let now = mongodb::bson::DateTime::from_system_time(now);
        let retired = purge::retire_deleted_sandboxes(self, now).await;
        let manifests = purge::cleanup_due(self, now).await;
        let tombstones = tombstones::cleanup_due(self, now).await;
        Ok(retired? + manifests? + tombstones?)
    }
}

#[derive(Clone, Copy)]
enum ArchiveUploadScope {
    Snapshot(SnapshotExportOrigin),
    Historical,
}

#[derive(Clone)]
struct SandboxCheckpointArchiveStore {
    store: MongoCheckpointObjectStore,
    sandbox_id: String,
    scope: ArchiveUploadScope,
}

#[async_trait::async_trait]
impl CheckpointArchiveStore for SandboxCheckpointArchiveStore {
    async fn upload(
        &self,
        archive: CheckpointArchiveUpload,
    ) -> AdapterResult<CheckpointArchiveReceipt> {
        match self.scope {
            ArchiveUploadScope::Snapshot(origin) => {
                upload::upload(&self.store, &self.sandbox_id, origin, archive).await
            }
            ArchiveUploadScope::Historical => {
                Err(rejected("historical archive access is read-only"))
            }
        }
    }

    async fn download(&self, object_reference: &str) -> AdapterResult<CheckpointArchiveDownload> {
        download::download(&self.store, &self.sandbox_id, object_reference).await
    }
}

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

#[cfg(test)]
impl MongoCheckpointObjectStore {
    pub(crate) async fn verify_export_retry_fixture(&self) {
        use model::{read_manifest, sha256_hex, ArchiveIdentity, ArchiveState, ManifestDoc};
        use mongodb::bson::{doc, DateTime};

        fn input(payload: &[u8]) -> CheckpointArchiveUpload {
            let sha256 = sha256_hex(payload);
            let (send, chunks) = tokio::sync::mpsc::channel(1);
            send.try_send(Ok(payload.to_vec())).unwrap();
            CheckpointArchiveUpload {
                object_reference: format!("home-{sha256}.cma"),
                sha256,
                size_bytes: payload.len() as u64,
                chunks,
            }
        }

        const PAYLOAD: &[u8] = b"retained snapshot retry fixture";
        let archive = input(PAYLOAD);
        let identity = ArchiveIdentity::from_input(
            archive.object_reference,
            archive.sha256,
            archive.size_bytes,
        )
        .unwrap();

        for (sandbox, already_transferred) in
            [("sbx_admission_retry", false), ("sbx_transfer_retry", true)]
        {
            let origin = SnapshotExportOrigin {
                capture_epoch: 7,
                claim_fence: 4,
            };
            let stage =
                ManifestDoc::for_snapshot_export(sandbox, &identity, origin, DateTime::now())
                    .unwrap();
            publication::admit(self, &stage).await.unwrap();
            if already_transferred {
                self.objects
                    .upload(&stage.object_key, input(PAYLOAD))
                    .await
                    .unwrap();
            }

            let reopened = Self::open(&self.client, &self.manifests.namespace().db)
                .await
                .unwrap();
            let writer = reopened.for_snapshot_export(sandbox, 7, 4).unwrap();
            let bad = writer.upload(input(b"different bytes")).await.unwrap_err();
            assert!(
                matches!(bad, AdapterError::Rejected(ref detail) if detail.contains("conflicting metadata"))
            );
            let row = reopened
                .manifests
                .find_one(doc! {"_id": &stage.id})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(read_manifest(row).unwrap(), stage);

            let peer_writer = self.for_snapshot_export(sandbox, 7, 4).unwrap();
            let (first, second) = tokio::join!(
                writer.upload(input(PAYLOAD)),
                peer_writer.upload(input(PAYLOAD)),
            );
            assert_eq!(first.unwrap(), identity.receipt());
            assert_eq!(second.unwrap(), identity.receipt());
            let row = reopened
                .manifests
                .find_one(doc! {"_id": &stage.id})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(read_manifest(row).unwrap().state, ArchiveState::Published);
            assert_eq!(
                reopened
                    .manifests
                    .count_documents(doc! {"sandbox_id": sandbox})
                    .await
                    .unwrap(),
                1
            );
        }

        for (sandbox, delete) in [("sbx_expired_export", false), ("sbx_deleted_export", true)] {
            let origin = SnapshotExportOrigin {
                capture_epoch: 7,
                claim_fence: 4,
            };
            let mut stage =
                ManifestDoc::for_snapshot_export(sandbox, &identity, origin, DateTime::now())
                    .unwrap();
            stage.cleanup_after = DateTime::from_millis(DateTime::now().timestamp_millis() - 1_000);
            publication::admit(self, &stage).await.unwrap();
            let writer = self.for_snapshot_export(sandbox, 7, 4).unwrap();
            let expired = writer.upload(input(PAYLOAD)).await.unwrap_err();
            assert_eq!(
                expired,
                unavailable("checkpoint archive upload lifetime expired")
            );

            if delete {
                self.cleanup_due(std::time::SystemTime::now())
                    .await
                    .unwrap();
                assert!(self
                    .manifests
                    .find_one(doc! {"_id": &stage.id})
                    .await
                    .unwrap()
                    .is_none());
                assert!(self
                    .tombstones
                    .find_one(doc! {"_id": &stage.id})
                    .await
                    .unwrap()
                    .is_some());
                assert_eq!(
                    writer.upload(input(PAYLOAD)).await,
                    Err(rejected("snapshot export stage was deleted"))
                );
                assert!(self
                    .manifests
                    .find_one(doc! {"_id": &stage.id})
                    .await
                    .unwrap()
                    .is_none());
            } else {
                let row = self
                    .manifests
                    .find_one(doc! {"_id": &stage.id})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(read_manifest(row).unwrap(), stage);
            }
        }

        let sandbox = "sbx_historical_read";
        let historical = ManifestDoc::new(sandbox, &identity, DateTime::now());
        publication::admit(self, &historical).await.unwrap();
        self.objects
            .upload(&historical.object_key, input(PAYLOAD))
            .await
            .unwrap();
        publication::publish(self, &historical, &identity)
            .await
            .unwrap();
        let reader = self.for_sandbox(sandbox).unwrap();
        assert_eq!(
            reader.upload(input(PAYLOAD)).await,
            Err(rejected("historical archive access is read-only"))
        );
        let mut archived = reader.download(&identity.object_reference).await.unwrap();
        assert_eq!(archived.chunks.recv().await.unwrap().unwrap(), PAYLOAD);
        assert!(archived.chunks.recv().await.is_none());
    }
}
