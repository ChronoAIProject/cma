#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn cleanup_respects_extended_and_legacy_recorded_upload_deadlines() {
    let (client, store, database) = test_store("upload_deadline").await;
    let archive = b"staged upload with a retained deadline";
    let (reference, sha256) = sealed(archive);
    let identity = ArchiveIdentity::from_input(reference, sha256, archive.len() as u64).unwrap();
    let now = DateTime::now();
    let current = ManifestDoc::new("sbx_upload_deadline", &identity, now);
    let mut legacy = ManifestDoc::new("sbx_upload_deadline", &identity, now);
    legacy.cleanup_after = DateTime::from_millis(now.timestamp_millis() + 600_000);
    assert_eq!(
        current.cleanup_after.timestamp_millis() - now.timestamp_millis(),
        1_200_000
    );
    for stage in [&legacy, &current] {
        seed_manifest(&store, stage).await;
        store
            .objects
            .upload(&stage.object_key, upload(archive.to_vec()))
            .await
            .unwrap();
    }
    drop(store);
    let store = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    for stage in [&legacy, &current] {
        let recorded = store
            .manifests
            .find_one(doc! { "_id": &stage.id })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(super::model::read_manifest(recorded).unwrap(), *stage);
    }

    for elapsed in [599_u64, 600, 1_199, 1_200] {
        store
            .cleanup_due(now.to_system_time() + std::time::Duration::from_secs(elapsed))
            .await
            .unwrap();
        for (stage, deadline) in [(&legacy, 600), (&current, 1_200)] {
            let recorded = store
                .manifests
                .find_one(doc! { "_id": &stage.id })
                .await
                .unwrap();
            let downloaded = store
                .objects
                .download(
                    &stage.object_key,
                    &identity.object_reference,
                    &identity.sha256,
                    identity.size_bytes,
                )
                .await;
            if elapsed < deadline {
                assert_eq!(
                    super::model::read_manifest(recorded.unwrap()).unwrap(),
                    *stage
                );
                assert_eq!(bytes(downloaded.unwrap()).await.unwrap(), archive);
            } else {
                assert!(recorded.is_none());
                assert!(downloaded.is_err());
                assert!(store
                    .tombstones
                    .find_one(doc! { "_id": &stage.id, "object_key": &stage.object_key })
                    .await
                    .unwrap()
                    .is_some());
            }
        }
    }
    client.database(&database).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn purge_preserves_early_deletion_intent_and_reclaims_a_late_upload() {
    let (client, store, database) = test_store("orphan").await;
    let archive = b"closed but unpublished stage";
    let (object_reference, sha256) = sealed(archive);
    let identity =
        ArchiveIdentity::from_input(object_reference.clone(), sha256, archive.len() as u64)
            .unwrap();
    let manifest = ManifestDoc::new("sbx_orphan", &identity, DateTime::now());
    seed_manifest(&store, &manifest).await;
    store.purge_sandbox("sbx_orphan").await.unwrap();
    assert!(store
        .tombstones
        .find_one(doc! { "_id": &manifest.id })
        .await
        .unwrap()
        .is_some());
    // Simulate a backend finishing an already-admitted upload after the first DELETE/404.
    store
        .objects
        .upload(&manifest.object_key, upload(archive.to_vec()))
        .await
        .unwrap();
    assert!(store
        .for_sandbox("sbx_orphan")
        .unwrap()
        .download(&object_reference)
        .await
        .is_err());
    let after_client_deadline =
        manifest.cleanup_after.to_system_time() + std::time::Duration::from_secs(3_600);
    store.cleanup_due(after_client_deadline).await.unwrap();
    assert!(store
        .manifests
        .find_one(doc! { "_id": &manifest.id })
        .await
        .unwrap()
        .is_none());
    assert!(store
        .objects
        .download(
            &manifest.object_key,
            &identity.object_reference,
            &identity.sha256,
            identity.size_bytes
        )
        .await
        .is_err());
    assert!(store
        .tombstones
        .find_one(doc! { "_id": &manifest.id })
        .await
        .unwrap()
        .is_some());
    drop(store);
    let store = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    // Even another late write after a restart and a completed cleanup is owned.
    store
        .objects
        .upload(&manifest.object_key, upload(archive.to_vec()))
        .await
        .unwrap();
    store
        .cleanup_due(after_client_deadline + std::time::Duration::from_secs(7_200))
        .await
        .unwrap();
    assert!(store
        .objects
        .download(
            &manifest.object_key,
            &identity.object_reference,
            &identity.sha256,
            identity.size_bytes
        )
        .await
        .is_err());
    store.purge_sandbox("sbx_orphan").await.unwrap();
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn uncertain_external_deletion_retains_durable_work_for_retry() {
    let (client, base, database) = test_store("delete_retry").await;
    let storage = std::sync::Arc::new(FailedDeleteStore {
        delegate: base.objects,
        fail_next: std::sync::atomic::AtomicBool::new(true),
    });
    let store = MongoCheckpointObjectStore::open_with_storage(&client, &database, storage.clone())
        .await
        .unwrap();
    let archive = b"abandoned stage pending external deletion";
    let (reference, sha256) = sealed(archive);
    let identity = ArchiveIdentity::from_input(reference, sha256, archive.len() as u64).unwrap();
    let stage = ManifestDoc::new("sbx_delete_retry", &identity, DateTime::now());
    seed_manifest(&store, &stage).await;
    store
        .objects
        .upload(&stage.object_key, upload(archive.to_vec()))
        .await
        .unwrap();
    assert!(store
        .cleanup_due(stage.cleanup_after.to_system_time())
        .await
        .is_err());
    assert!(store
        .manifests
        .find_one(doc! { "_id": &stage.id, "state": "deleting" })
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        store
            .cleanup_due(stage.cleanup_after.to_system_time())
            .await
            .unwrap(),
        1
    );
    assert!(store
        .manifests
        .find_one(doc! { "_id": &stage.id })
        .await
        .unwrap()
        .is_none());
    assert!(store
        .objects
        .download(
            &stage.object_key,
            &identity.object_reference,
            &identity.sha256,
            identity.size_bytes
        )
        .await
        .is_err());
    storage
        .fail_next
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let first_retry = stage.cleanup_after.to_system_time() + std::time::Duration::from_secs(61);
    assert!(store.cleanup_due(first_retry).await.is_err());
    let tombstone = store
        .tombstones
        .find_one(doc! { "_id": &stage.id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tombstone.get_i64("attempts").unwrap(), 1);
    assert!(
        tombstone
            .get_datetime("next_attempt_at")
            .unwrap()
            .to_system_time()
            > first_retry
    );
    assert_eq!(
        store
            .cleanup_due(first_retry + std::time::Duration::from_secs(3_600))
            .await
            .unwrap(),
        1
    );
    assert!(store
        .tombstones
        .find_one(doc! { "_id": &stage.id })
        .await
        .unwrap()
        .is_some());
    client.database(&database).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn publication_keeps_latest_archive_and_prunes_all_parts_of_evicted_generations() {
    let (client, _, database) = test_store("retention").await;
    let store = MongoSandboxStore::open(&client, &database).await.unwrap();
    let mut current =
        frozen_publication::checkpoint_publication_sandbox("sbx_checkpoint_retention");
    store.create_sandbox(current.clone()).await.unwrap();

    let first = stored_checkpoint(&store, &current, 1, b"shared generation").await;
    publish(&store, &mut current, first.clone()).await;
    let second = stored_checkpoint(&store, &current, 2, b"shared generation").await;
    assert_eq!(second.object_reference, first.object_reference);
    publish(&store, &mut current, second).await;
    let shared_key = object_key(&store, &current, &first.object_reference).await;

    let third = stored_checkpoint(&store, &current, 3, b"third generation").await;
    let third_key = object_key(&store, &current, &third.object_reference).await;
    publish(&store, &mut current, third.clone()).await;
    assert_archive_present(&store, &current, &third.object_reference).await;

    let fourth = stored_checkpoint(&store, &current, 4, b"fourth generation").await;
    publish(&store, &mut current, fourth.clone()).await;
    let mut download = layer2_core::sandbox::HierarchyReadStore::read_snapshot_archive(
        &store,
        &current.id,
        &fourth,
    )
    .await
    .unwrap();
    assert_eq!(download.size_bytes, b"fourth generation".len() as u64);
    let mut downloaded = Vec::new();
    while let Some(chunk) = download.chunks.recv().await {
        downloaded.extend(chunk.unwrap());
    }
    assert_eq!(downloaded, b"fourth generation");
    let mut mismatched = fourth.clone();
    mismatched.sha256 = "0".repeat(64);
    assert!(matches!(
        layer2_core::sandbox::HierarchyReadStore::read_snapshot_archive(
            &store,
            &current.id,
            &mismatched
        )
        .await,
        Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(_)),
    ));
    store
        .checkpoint_objects
        .cleanup_due(std::time::SystemTime::now())
        .await
        .unwrap();
    assert_archive_absent(&store, &current, &first.object_reference, &shared_key).await;
    assert_archive_absent(&store, &current, &third.object_reference, &third_key).await;
    assert_archive_present(&store, &current, &fourth.object_reference).await;
    assert_eq!(
        store
            .checkpoint_objects
            .manifests
            .count_documents(doc! { "sandbox_id": current.id.as_str() })
            .await
            .unwrap(),
        1
    );
    client.database(&database).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cleanup_reclaims_legacy_deleted_snapshots_without_purging_retained_records() {
    let (client, _, database) = test_store("backfill").await;
    let store = MongoSandboxStore::open(&client, &database).await.unwrap();
    let retired = retired_sandbox("sbx_legacy_deleted");
    let active = active_sandbox("sbx_keep_live");
    store.create_sandbox(retired.clone()).await.unwrap();
    store.create_sandbox(active.clone()).await.unwrap();
    let first = stored_checkpoint(&store, &retired, 1, b"old snapshot").await;
    let second = stored_checkpoint(&store, &retired, 2, b"latest deleted snapshot").await;
    let live = stored_checkpoint(&store, &active, 1, b"live snapshot").await;
    let old_key = object_key(&store, &retired, &first.object_reference).await;
    let latest_key = object_key(&store, &retired, &second.object_reference).await;
    let missing = seed_legacy_archive(
        &store.checkpoint_objects,
        "sbx_missing_parent",
        b"unclassified archive",
    )
    .await;
    let now = std::time::SystemTime::now();
    assert_eq!(store.checkpoint_objects.cleanup_due(now).await.unwrap(), 3);
    assert_archive_absent(&store, &retired, &first.object_reference, &old_key).await;
    assert_archive_absent(&store, &retired, &second.object_reference, &latest_key).await;
    assert_archive_present(&store, &active, &live.object_reference).await;
    assert_eq!(
        store.get_sandbox(&retired.id).await.unwrap(),
        Some(retired.clone())
    );
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
    assert!(store
        .checkpoint_objects
        .gates
        .find_one(doc! { "_id": retired.id.as_str(), "retired": true })
        .await
        .unwrap()
        .is_some());
    assert!(store
        .checkpoint_objects
        .gates
        .find_one(doc! { "_id": "sbx_missing_parent", "retired": true })
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        bytes(
            store
                .checkpoint_objects
                .for_sandbox("sbx_missing_parent")
                .unwrap()
                .download(&missing.object_reference)
                .await
                .unwrap()
        )
        .await
        .unwrap(),
        b"unclassified archive"
    );
    assert_eq!(store.checkpoint_objects.cleanup_due(now).await.unwrap(), 0);
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn legacy_snapshot_cleanup_refuses_inconsistent_retired_authority() {
    let (client, _, database) = test_store("retired_corrupt").await;
    let store = MongoSandboxStore::open(&client, &database).await.unwrap();
    let retired = retired_sandbox("sbx_invalid_retired");
    store.create_sandbox(retired.clone()).await.unwrap();
    let checkpoint = stored_checkpoint(&store, &retired, 1, b"preserve on corrupt authority").await;
    store
        .sandboxes
        .update_one(
            doc! { "_id": retired.id.as_str() },
            doc! { "$set": { "name": "mismatched name" } },
        )
        .await
        .unwrap();
    assert!(store
        .checkpoint_objects
        .cleanup_due(std::time::SystemTime::now())
        .await
        .is_err());
    assert_archive_present(&store, &retired, &checkpoint.object_reference).await;
    assert!(store
        .checkpoint_objects
        .gates
        .find_one(doc! { "_id": retired.id.as_str(), "retired": true })
        .await
        .unwrap()
        .is_none());
    client.database(&database).drop().await.unwrap();
}
