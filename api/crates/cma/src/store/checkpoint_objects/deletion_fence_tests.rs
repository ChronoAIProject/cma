use super::*;
use crate::store::CheckpointBlobStore;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct FinalDeleteStore {
    delegate: Arc<dyn CheckpointBlobStore>,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl CheckpointBlobStore for FinalDeleteStore {
    async fn upload(&self, key: &str, archive: CheckpointArchiveUpload) -> AdapterResult<()> {
        self.delegate.upload(key, archive).await
    }
    async fn download(
        &self,
        key: &str,
        reference: &str,
        sha256: &str,
        size: u64,
    ) -> AdapterResult<CheckpointArchiveDownload> {
        self.delegate.download(key, reference, sha256, size).await
    }
    async fn delete(&self, key: &str) -> AdapterResult<()> {
        self.delegate.delete(key).await
    }
    async fn finalize_delete(&self, key: &str) -> AdapterResult<bool> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.delete(key).await?;
        Ok(true)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn confirmed_fence_ends_legacy_tombstone_retries_after_restart() {
    let (client, base, database) = test_store("fence_settle").await;
    let archive = b"uncertain upload";
    let (reference, digest) = sealed(archive);
    let identity = ArchiveIdentity::from_input(reference, digest, archive.len() as u64).unwrap();
    let stage = ManifestDoc::new("sbx_fence_settlement", &identity, DateTime::now());
    seed_manifest(&base, &stage).await;
    base.objects
        .upload(&stage.object_key, upload(archive.to_vec()))
        .await
        .unwrap();
    base.cleanup_due(stage.cleanup_after.to_system_time())
        .await
        .unwrap();
    assert_eq!(base.tombstones.count_documents(doc! {}).await.unwrap(), 1);
    let storage = Arc::new(FinalDeleteStore {
        delegate: base.objects.clone(),
        calls: AtomicUsize::new(0),
    });
    drop(base);
    let store = MongoCheckpointObjectStore::open_with_storage(&client, &database, storage.clone())
        .await
        .unwrap();
    let due = stage.cleanup_after.to_system_time() + std::time::Duration::from_secs(3_600);
    assert_eq!(store.cleanup_due(due).await.unwrap(), 1);
    let settled = store
        .tombstones
        .find_one(doc! {"_id": &stage.id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.get_str("object_key").unwrap(), stage.object_key);
    assert!(settled.get_datetime("deletion_fenced_at").is_ok());
    assert!(!settled.contains_key("next_attempt_at"));
    drop(store);
    let reopened =
        MongoCheckpointObjectStore::open_with_storage(&client, &database, storage.clone())
            .await
            .unwrap();
    for day in 1..=7 {
        assert_eq!(
            reopened
                .cleanup_due(due + std::time::Duration::from_secs(day * 86_400))
                .await
                .unwrap(),
            0
        );
    }
    assert_eq!(storage.calls.load(Ordering::SeqCst), 1);
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn confirmed_fence_cleans_uncertain_stage_without_creating_a_tombstone() {
    let (client, base, database) = test_store("fenced_stage").await;
    let storage = Arc::new(FinalDeleteStore {
        delegate: base.objects.clone(),
        calls: AtomicUsize::new(0),
    });
    let store = MongoCheckpointObjectStore::open_with_storage(&client, &database, storage.clone())
        .await
        .unwrap();
    let archive = b"uncertain stage";
    let (reference, digest) = sealed(archive);
    let identity = ArchiveIdentity::from_input(reference, digest, archive.len() as u64).unwrap();
    let stage = ManifestDoc::new("sbx_fenced_stage", &identity, DateTime::now());
    seed_manifest(&store, &stage).await;
    store
        .objects
        .upload(&stage.object_key, upload(archive.to_vec()))
        .await
        .unwrap();
    assert_eq!(
        store
            .cleanup_due(stage.cleanup_after.to_system_time())
            .await
            .unwrap(),
        1
    );
    assert_eq!(store.manifests.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(store.tombstones.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(storage.calls.load(Ordering::SeqCst), 1);
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn historical_snapshot_cleanup_fences_only_the_abandoned_claim() {
    use super::super::model::SnapshotExportOrigin;

    let (client, store, database) = test_store("hist_fence").await;
    let archive = b"same archived bytes across claims";
    let (reference, digest) = sealed(archive);
    let identity =
        ArchiveIdentity::from_input(reference.clone(), digest, archive.len() as u64).unwrap();
    let now = DateTime::now();
    let sandbox = "sbx_historical_snapshots";
    let stage = |claim_fence| {
        ManifestDoc::historical_snapshot_fixture(
            sandbox,
            &identity,
            SnapshotExportOrigin {
                capture_epoch: 7,
                claim_fence,
            },
            now,
        )
        .unwrap()
    };
    let mut abandoned = stage(4);
    abandoned.cleanup_after = now;
    abandoned.state = ArchiveState::Deleting;
    abandoned.upload_confirmed = true;
    let mut published = stage(5);
    published.state = ArchiveState::Published;
    published.upload_confirmed = true;
    assert_ne!(abandoned.object_key, published.object_key);
    for manifest in [&abandoned, &published] {
        store
            .objects
            .upload(&manifest.object_key, upload(archive.to_vec()))
            .await
            .unwrap();
        seed_manifest(&store, manifest).await;
    }

    let foreign_id = "sbx_foreign_historical_snapshot";
    let foreign = seed_legacy_archive(&store, foreign_id, archive).await;
    let shared_id = format!("shared_{}", abandoned.id);
    store
        .manifests
        .insert_one(doc! {
            "_id": &shared_id,
            "document_schema_version": abandoned.document_schema_version,
            "state": "shared_receipt",
            "sandbox_id": sandbox,
            "snapshot_export": { "capture_epoch": 7_i64, "claim_fence": 4_i64 },
            "object_reference": &published.object_reference,
            "sha256": &published.sha256,
            "size_bytes": published.size_bytes,
            "published_stage_id": &published.id,
        })
        .await
        .unwrap();

    assert_eq!(store.cleanup_due(now.to_system_time()).await.unwrap(), 1);
    assert!(store
        .manifests
        .find_one(doc! {"_id": &abandoned.id})
        .await
        .unwrap()
        .is_none());
    let fence = store
        .tombstones
        .find_one(doc! {"_id": &abandoned.id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fence.get_str("object_key").unwrap(), abandoned.object_key);
    assert!(store
        .objects
        .download(
            &abandoned.object_key,
            &reference,
            &identity.sha256,
            identity.size_bytes
        )
        .await
        .is_err());

    let reader = store.for_sandbox(sandbox).unwrap();
    assert_eq!(
        bytes(reader.download(&reference).await.unwrap())
            .await
            .unwrap(),
        archive
    );
    let row = store
        .manifests
        .find_one(doc! {"_id": &published.id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(super::super::model::read_manifest(row).unwrap(), published);
    let shared = store
        .manifests
        .find_one(doc! {"_id": &shared_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(shared.get_str("published_stage_id").unwrap(), published.id);
    assert_eq!(
        shared.get_str("object_reference").unwrap(),
        published.object_reference
    );
    assert_eq!(shared.get_str("sha256").unwrap(), published.sha256);
    assert_eq!(shared.get_i64("size_bytes").unwrap(), published.size_bytes);
    assert_eq!(
        shared.get_document("snapshot_export").unwrap(),
        &doc! {
            "capture_epoch": 7_i64, "claim_fence": 4_i64
        }
    );
    drop(reader);
    drop(store);
    let reopened = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    reopened.purge_sandbox(sandbox).await.unwrap();
    assert_eq!(
        reopened
            .manifests
            .count_documents(doc! {"sandbox_id": sandbox})
            .await
            .unwrap(),
        0
    );
    assert!(reopened
        .manifests
        .find_one(doc! {"_id": &shared_id})
        .await
        .unwrap()
        .is_none());
    assert!(reopened
        .for_sandbox(sandbox)
        .unwrap()
        .download(&reference)
        .await
        .is_err());
    let foreign_reader = reopened.for_sandbox(foreign_id).unwrap();
    assert_eq!(
        bytes(
            foreign_reader
                .download(&foreign.object_reference)
                .await
                .unwrap()
        )
        .await
        .unwrap(),
        archive
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn due_tombstone_checks_archive_hold_before_finalizing_object() {
    use crate::store::checkpoint_objects::tombstones;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::retirement_archive::RetirementArchiveRequirement;

    let (client, base, database) = test_store("tombstone_hold_order").await;
    let resources = MongoSandboxStore::open(&client, &database).await.unwrap();
    let storage = Arc::new(FinalDeleteStore {
        delegate: base.objects.clone(),
        calls: AtomicUsize::new(0),
    });
    let store = MongoCheckpointObjectStore::open_with_storage(&client, &database, storage.clone())
        .await
        .unwrap();

    let mut parent = sandbox("sbx_tombstone_archive_hold");
    let now = DateTime::now();
    let lease = ActiveOpLease::successor(
        parent.operation_lease(),
        uuid::Uuid::new_v4().to_string(),
        MajorOpKind::RetireSandbox,
        "fixture-worker".into(),
        now.timestamp_millis(),
    )
    .unwrap();
    parent
        .begin_retirement(layer2_core::now_rfc3339(), lease.clone())
        .unwrap();
    parent.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
        format: 1,
        operation_id: lease.op_id.clone(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    });
    let mut row = crate::store::sandboxes::sandbox_document(&parent, 0).unwrap();
    row.insert(
        "op_lease",
        mongodb::bson::serialize_to_bson(&lease).unwrap(),
    );
    resources.sandboxes.insert_one(row).await.unwrap();

    let payload = b"late archive held for retirement";
    let (reference, digest) = sealed(payload);
    let identity = ArchiveIdentity::from_input(reference, digest, payload.len() as u64).unwrap();
    let manifest = ManifestDoc::new(parent.id.as_str(), &identity, now);
    store
        .objects
        .upload(&manifest.object_key, upload(payload.to_vec()))
        .await
        .unwrap();
    let pending = doc! {
        "_id": &manifest.id,
        "document_schema_version": manifest.document_schema_version,
        "object_key": &manifest.object_key,
        "next_attempt_at": now,
        "attempts": 0_i64,
    };
    store.tombstones.insert_one(pending.clone()).await.unwrap();

    assert_eq!(tombstones::cleanup_due(&store, now).await.unwrap(), 0);
    assert_eq!(storage.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        store
            .tombstones
            .find_one(doc! {"_id": &manifest.id})
            .await
            .unwrap(),
        Some(pending.clone()),
    );

    resources
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"retained_sandbox_quarantine": true}},
        )
        .await
        .unwrap();
    let error = tombstones::cleanup_due(&store, now).await.unwrap_err();
    assert!(matches!(
        error,
        AdapterError::Unavailable(message) if message == "retirement archive authority is unavailable"
    ));
    assert_eq!(storage.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        store
            .tombstones
            .find_one(doc! {"_id": &manifest.id})
            .await
            .unwrap(),
        Some(pending),
    );

    resources
        .sandboxes
        .delete_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap();
    assert_eq!(tombstones::cleanup_due(&store, now).await.unwrap(), 1);
    assert_eq!(storage.calls.load(Ordering::SeqCst), 1);
    let settled = store
        .tombstones
        .find_one(doc! {"_id": &manifest.id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.get_str("object_key").unwrap(), manifest.object_key);
    assert_eq!(settled.get_datetime("deletion_fenced_at").unwrap(), &now);
    assert!(!settled.contains_key("next_attempt_at"));

    client.database(&database).drop().await.unwrap();
}
