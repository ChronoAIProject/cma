use super::background_checkpoint_tests::{export_dependencies, fixture};
use super::*;
use crate::sandbox::offline_snapshot_export::{
    ExportDependencies, OfflineSnapshotExport, SnapshotExportArchiveFactory,
};
use crate::store::{MongoCheckpointObjectStore, MongoSandboxStore};
use layer2_core::sandbox::{
    store::AgentStore, HierarchyReadStore, RuntimeBinding, SandboxCheckpointRef,
};
use layer3_adapter::{
    hosted::CheckpointArchiveStore, HomeSnapshotStore as _, RuntimeProvisionRequest, SandboxSpec,
};
use mongodb::{
    bson::{doc, Document},
    Client,
};

pub(super) struct UnusedArchiveFactory;
impl SnapshotExportArchiveFactory for UnusedArchiveFactory {
    fn for_export(
        &self,
        _: &str,
        _: u64,
        _: u64,
    ) -> layer3_adapter::Result<Arc<dyn CheckpointArchiveStore>> {
        Ok(Arc::new(UnusedArchiveFactory))
    }
}

#[async_trait::async_trait]
impl CheckpointArchiveStore for UnusedArchiveFactory {
    async fn upload(
        &self,
        _: layer3_adapter::hosted::CheckpointArchiveUpload,
    ) -> layer3_adapter::Result<layer3_adapter::hosted::CheckpointArchiveReceipt> {
        panic!("provider fixture supplies its own verified export receipt")
    }
    async fn download(
        &self,
        _: &str,
    ) -> layer3_adapter::Result<layer3_adapter::hosted::CheckpointArchiveDownload> {
        panic!("no archive reads in maintenance")
    }
}

#[tokio::test]
async fn first_offline_export_waits_for_the_policy_interval_across_restart() {
    let (harness, original, scheduled, homes) = fixture().await;
    let interval = Duration::from_secs(harness.policy.checkpoint_interval_seconds);
    let runtime_bound = scheduled - interval - Duration::from_secs(1);
    let source = Arc::new(MutablePolicy(Mutex::new(harness.policy.clone())));
    for elapsed in [1, 120, 599, 600] {
        let worker = OfflineSnapshotExport::new(
            harness.store.clone(),
            "restarted-export-worker".into(),
            source.clone(),
            export_dependencies(&homes),
        );
        assert_eq!(
            worker
                .run_once(runtime_bound + Duration::from_secs(elapsed))
                .await,
            Ok(0)
        );
        assert_eq!(harness.stored(&original.id).await, original);
    }

    source.0.lock().unwrap().checkpoint_interval_seconds = 600;
    let worker = OfflineSnapshotExport::new(
        harness.store.clone(),
        "new-policy-export-worker".into(),
        source.clone(),
        export_dependencies(&homes),
    );
    assert_eq!(
        worker
            .run_once(runtime_bound + Duration::from_secs(600))
            .await,
        Ok(1)
    );
    let current = harness.stored(&original.id).await;
    assert_eq!(
        current
            .lifecycle
            .background_checkpoint
            .as_ref()
            .unwrap()
            .plan
            .snapshot
            .epoch,
        1
    );
    assert_eq!(current.work, original.work);

    worker
        .run_once(runtime_bound + Duration::from_secs(601))
        .await
        .unwrap();
    assert_eq!(
        harness
            .stored(&original.id)
            .await
            .lifecycle
            .checkpoint_epoch_high_water,
        1
    );
}

#[tokio::test]
async fn offline_export_leaves_homeless_records_and_their_runtime_untouched() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (original, now) = active_export_source(&harness).await;
    assert!(original.lifecycle.home.is_none());
    harness
        .store
        .create_sandbox(original.clone())
        .await
        .unwrap();
    let runtime_calls = harness.backend.requests().await.len();
    let homes = Arc::new(background_checkpoint_tests::SnapshotProvider::default());
    let worker = OfflineSnapshotExport::new(
        harness.store.clone(),
        "export-worker".into(),
        Arc::new(harness.policy.clone()),
        export_dependencies(&homes),
    );
    assert_eq!(
        worker.run_once(now + Duration::from_secs(86_401)).await,
        Ok(0)
    );
    assert_eq!(harness.stored(&original.id).await, original);
    assert_eq!(harness.backend.requests().await.len(), runtime_calls);
}

pub(super) async fn active_export_source(harness: &Harness) -> (Sandbox, SystemTime) {
    let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
    active.id = SandboxId::generate();
    active.lifecycle.home = None;
    let now = start_time(&active);
    let runtime = harness
        .adapter
        .provision_runtime(&RuntimeProvisionRequest::new(
            1,
            SandboxSpec {
                sandbox_id: active.id.to_string(),
                ..SandboxSpec::default()
            },
        ))
        .await
        .unwrap();
    active.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: runtime.0,
        runtime_version: runtime_image(),
        provision_generation: Some(1),
        bound_at: rfc3339_at(now),
    });
    active.validate().unwrap();
    (active, now)
}

pub(super) async fn transfer_snapshot_fixture(
    archive: &dyn CheckpointArchiveStore,
    payload: &[u8],
) -> layer3_adapter::Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(payload));
    let (send, chunks) = tokio::sync::mpsc::channel(1);
    send.try_send(Ok(payload.to_vec())).unwrap();
    drop(send);
    let object_reference = format!("home-{digest}.cma");
    let uploaded = archive
        .upload(layer3_adapter::hosted::CheckpointArchiveUpload {
            object_reference: object_reference.clone(),
            sha256: digest.clone(),
            size_bytes: payload.len() as u64,
            chunks,
        })
        .await?;
    assert_eq!(uploaded.object_reference, object_reference);
    assert_eq!(uploaded.sha256, digest);
    assert_eq!(uploaded.size_bytes, payload.len() as u64);
    Ok((digest, uploaded.size_bytes))
}

pub(super) async fn verify_offline_export_in_mongo(client: &Client, database: &str) {
    let (harness, mut original, now, mut homes) = fixture().await;
    let payload = b"synthetic exported home";
    Arc::get_mut(&mut homes).unwrap().upload_payload = Some(payload.to_vec());
    let objects = Arc::new(
        MongoCheckpointObjectStore::open(client, database)
            .await
            .unwrap(),
    );
    let store = Arc::new(MongoSandboxStore::open(client, database).await.unwrap());
    original.revision = 1;
    store.create_sandbox(original.clone()).await.unwrap();
    let agent = lifecycle_queue_tests::ready_agent(&original, now);
    store.create_agent(agent.clone()).await.unwrap();

    let worker = |store: Arc<MongoSandboxStore>| {
        OfflineSnapshotExport::new(
            store,
            "export-worker".into(),
            Arc::new(harness.policy.clone()),
            ExportDependencies {
                objects: objects.clone(),
                ..export_dependencies(&homes)
            },
        )
    };
    for step in 0..7 {
        assert_eq!(
            worker(store.clone())
                .run_once(now + Duration::from_secs(step))
                .await,
            Ok(1)
        );
    }

    let uploaded = store.get_sandbox(&original.id).await.unwrap().unwrap();
    let uploaded = uploaded.lifecycle.background_checkpoint.as_ref().unwrap();
    assert!(uploaded.progress.uploaded.is_some());
    let upload_fence = uploaded.work.next_fence - 1;
    assert_eq!(
        worker(store.clone())
            .run_once(now + Duration::from_secs(7))
            .await,
        Ok(1)
    );

    let reopened = Arc::new(MongoSandboxStore::open(client, database).await.unwrap());
    let published = reopened.get_sandbox(&original.id).await.unwrap().unwrap();
    let capture = published.lifecycle.background_checkpoint.as_ref().unwrap();
    assert!(capture.progress.published);
    let receipt = capture.progress.uploaded.as_ref().unwrap();
    let request = capture.export_request().unwrap();
    assert_eq!(
        request.snapshot.home,
        original
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
    );
    assert_eq!(request.snapshot.epoch, 1);
    assert_eq!(
        request.conversations[0].conversation_id,
        agent.conversation.conversation_id.as_deref().unwrap()
    );

    let rows = client
        .database(database)
        .collection::<Document>("checkpoints");
    let filter = doc! { "sandbox_id": original.id.as_str() };
    assert_eq!(rows.count_documents(filter.clone()).await.unwrap(), 1);
    let row = rows.find_one(filter).await.unwrap().unwrap();
    let stored: SandboxCheckpointRef =
        mongodb::bson::deserialize_from_document(row.get_document("record").unwrap().clone())
            .unwrap();
    stored.validate_export(&request, receipt).unwrap();
    let mut download = reopened
        .read_snapshot_archive(&original.id, &stored)
        .await
        .unwrap();
    assert_eq!(download.size_bytes, payload.len() as u64);
    let mut bytes = Vec::new();
    while let Some(chunk) = download.chunks.recv().await {
        bytes.extend(chunk.unwrap());
    }
    assert_eq!(bytes, payload);
    let stage = client
        .database(database)
        .collection::<Document>("checkpoint_objects")
        .find_one(doc! { "sandbox_id": original.id.as_str(), "state": "published" })
        .await
        .unwrap()
        .unwrap();
    let origin = stage.get_document("snapshot_export").unwrap();
    assert_eq!(origin.get_i64("capture_epoch").unwrap(), 1);
    assert_eq!(
        origin.get_i64("claim_fence").unwrap(),
        i64::try_from(upload_fence).unwrap()
    );
    let mut mismatched = receipt.clone();
    mismatched.request_sha256 = "0".repeat(64);
    assert!(stored.validate_export(&request, &mismatched).is_err());

    let retained = homes.snapshot_inventory().await.unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].request, request.snapshot);
    assert_eq!(retained[0].receipt, request.observation.receipt);
    assert_eq!(
        worker(reopened.clone())
            .run_once(now + Duration::from_secs(8))
            .await,
        Ok(1)
    );
    assert_eq!(homes.snapshot_inventory().await.unwrap(), retained);
    let after = reopened.get_sandbox(&original.id).await.unwrap().unwrap();
    assert!(after.lifecycle.background_checkpoint.is_none());
    assert_eq!(after.lifecycle.home, original.lifecycle.home);
    assert_eq!(after.lifecycle.checkpoints.latest, Some(stored));
    assert_eq!(reopened.get_agent(&agent.id).await.unwrap(), Some(agent));

    let second = now + Duration::from_secs(3600);
    for step in 0..8 {
        assert_eq!(
            worker(reopened.clone())
                .run_once(second + Duration::from_secs(step))
                .await,
            Ok(1)
        );
    }
    let inventory = homes.snapshot_inventory().await.unwrap();
    assert_eq!(inventory.len(), 2);
    assert_eq!(inventory[0], retained[0]);
    assert_eq!(inventory[1].request.epoch, 2);
    assert_eq!(
        worker(reopened.clone())
            .run_once(second + Duration::from_secs(8))
            .await,
        Ok(1)
    );
    assert_eq!(
        homes.snapshot_inventory().await.unwrap(),
        [inventory[1].clone()]
    );
}
