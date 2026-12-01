impl MongoCheckpointObjectStore {
    pub(crate) async fn verify_shared_archive_receipts(&self) {
        use super::model::{read_manifest, SnapshotExportOrigin, SHARED_RECEIPT_STATE};

        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let peer = Client::with_uri_str(uri).await.unwrap();
        let reopened = Self::open(&peer, &self.manifests.namespace().db)
            .await
            .unwrap();
        let archive = b"one archive reused by two exports";
        let (reference, digest) = sealed(archive);
        let identity =
            ArchiveIdentity::from_input(reference, digest, archive.len() as u64).unwrap();

        for (sandbox, concurrent) in [
            ("sbx_shared_sequential", false),
            ("sbx_shared_concurrent", true),
        ] {
            let stages = [
                SnapshotExportOrigin {
                    capture_epoch: 7,
                    claim_fence: 4,
                },
                SnapshotExportOrigin {
                    capture_epoch: 8,
                    claim_fence: 5,
                },
            ]
            .map(|origin| {
                ManifestDoc::for_snapshot_export(sandbox, &identity, origin, DateTime::now())
                    .unwrap()
            });
            let original = self.for_snapshot_export(sandbox, 7, 4).unwrap();
            let other = reopened.for_snapshot_export(sandbox, 8, 5).unwrap();
            let (first, second) = if concurrent {
                // Both captures completed their physical transfers before
                // either was able to publish its copy.
                for stage in &stages {
                    super::publication::admit(self, stage).await.unwrap();
                    self.objects
                        .upload(&stage.object_key, upload(archive.to_vec()))
                        .await
                        .unwrap();
                }
                tokio::join!(
                    original.upload(upload(archive.to_vec())),
                    other.upload(upload(archive.to_vec()))
                )
            } else {
                let first = original.upload(upload(archive.to_vec())).await;
                let second = other.upload(upload(archive.to_vec())).await;
                (first, second)
            };
            assert_eq!(first.unwrap(), identity.receipt());
            assert_eq!(second.unwrap(), identity.receipt());
            let published = doc! { "sandbox_id": sandbox, "state": "published" };
            assert_eq!(
                self.manifests
                    .count_documents(published.clone())
                    .await
                    .unwrap(),
                1
            );
            let canonical = self
                .manifests
                .find_one(published)
                .await
                .unwrap()
                .map(read_manifest)
                .unwrap()
                .unwrap();
            let duplicate = stages
                .iter()
                .find(|stage| stage.id != canonical.id)
                .unwrap();
            assert_eq!(self.manifests.count_documents(doc! {
                "sandbox_id": sandbox, "state": SHARED_RECEIPT_STATE, "published_stage_id": &canonical.id,
            }).await.unwrap(), 1);

            let cleanup_at = self
                .manifests
                .find_one(doc! { "_id": &duplicate.id })
                .await
                .unwrap()
                .map(read_manifest)
                .unwrap()
                .unwrap()
                .cleanup_after
                .to_system_time();
            self.cleanup_due(cleanup_at).await.unwrap();
            assert!(self
                .manifests
                .find_one(doc! { "_id": &duplicate.id })
                .await
                .unwrap()
                .is_none());
            assert!(self
                .tombstones
                .find_one(doc! { "_id": &duplicate.id })
                .await
                .unwrap()
                .is_some());
            assert!(self
                .objects
                .download(
                    &duplicate.object_key,
                    &identity.object_reference,
                    &identity.sha256,
                    identity.size_bytes
                )
                .await
                .is_err());

            let reopened = Self::open(&peer, &self.manifests.namespace().db)
                .await
                .unwrap();
            for stage in &stages {
                let origin = stage.snapshot_export.unwrap();
                let retry = reopened
                    .for_snapshot_export(sandbox, origin.capture_epoch, origin.claim_fence)
                    .unwrap();
                assert_eq!(
                    retry.upload(upload(archive.to_vec())).await.unwrap(),
                    identity.receipt()
                );
                assert_eq!(
                    retry
                        .upload(upload(b"different valid archive".to_vec()))
                        .await,
                    Err(super::rejected(
                        "snapshot export stage has conflicting metadata"
                    )),
                );
            }

            reopened.purge_sandbox(sandbox).await.unwrap();
            assert!(reopened
                .manifests
                .find_one(doc! { "sandbox_id": sandbox })
                .await
                .unwrap()
                .is_none());
            for retry in [&original, &other] {
                assert!(matches!(
                    retry.upload(upload(archive.to_vec())).await,
                    Err(AdapterError::Rejected(_))
                ));
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn upload_survives_reopening_and_download_revalidates_bytes() {
    let (client, store, database) = test_store("reopen").await;
    let original = b"durable archive after process replacement".to_vec();
    let authority = store.for_snapshot_export("sbx_reopen", 1, 1).unwrap();
    let receipt = authority.upload(upload(original.clone())).await.unwrap();
    drop(authority);
    drop(store);

    let reopened = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    let authority = reopened.for_sandbox("sbx_reopen").unwrap();
    let downloaded = authority.download(&receipt.object_reference).await.unwrap();
    assert_eq!(bytes(downloaded).await.unwrap(), original);
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn exact_replay_is_idempotent_and_changed_bytes_do_not_replace_authority() {
    let (client, store, database) = test_store("replay").await;
    let authority = store.for_snapshot_export("sbx_replay", 1, 1).unwrap();
    let original = b"original sealed checkpoint".to_vec();
    let first = authority.upload(upload(original.clone())).await.unwrap();
    let replay = authority.upload(upload(original.clone())).await.unwrap();
    assert_eq!(replay, first);

    let changed = b"changed! sealed checkpoint".to_vec();
    assert_eq!(changed.len(), original.len());
    let error = authority
        .upload(upload_as(
            changed,
            first.object_reference.clone(),
            first.sha256.clone(),
        ))
        .await
        .unwrap_err();
    assert!(matches!(error, AdapterError::Rejected(_)));
    let downloaded = authority.download(&first.object_reference).await.unwrap();
    assert_eq!(bytes(downloaded).await.unwrap(), original);
    client.database(&database).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn ownership_is_sandbox_confined_and_purge_does_not_cross_scope() {
    let (client, store, database) = test_store("ownership").await;
    let archive = b"same independently owned archive".to_vec();
    let first = store.for_snapshot_export("sbx_owner_one", 1, 1).unwrap();
    let second = store.for_snapshot_export("sbx_owner_two", 1, 1).unwrap();
    let receipt = first.upload(upload(archive.clone())).await.unwrap();

    assert!(matches!(
        second.download(&receipt.object_reference).await,
        Err(AdapterError::Rejected(_))
    ));
    let second_receipt = second.upload(upload(archive.clone())).await.unwrap();
    assert_eq!(second_receipt, receipt);

    store.purge_sandbox("sbx_owner_one").await.unwrap();
    assert!(matches!(
        first.download(&receipt.object_reference).await,
        Err(AdapterError::Rejected(_))
    ));
    let surviving = second
        .download(&second_receipt.object_reference)
        .await
        .unwrap();
    assert_eq!(bytes(surviving).await.unwrap(), archive);
    store.purge_sandbox("sbx_owner_one").await.unwrap();
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn corrupt_manifest_and_external_object_keys_are_rejected() {
    let (client, store, database) = test_store("corrupt").await;
    let authority = store.for_snapshot_export("sbx_corrupt", 1, 1).unwrap();
    let first = authority
        .upload(upload(b"manifest corruption target".to_vec()))
        .await
        .unwrap();
    store
        .manifests
        .update_one(
            doc! { "sandbox_id": "sbx_corrupt", "object_reference": &first.object_reference },
            doc! { "$set": { "document_schema_version": 2_i64 } },
        )
        .await
        .unwrap();
    assert!(matches!(
        authority.download(&first.object_reference).await,
        Err(AdapterError::Unavailable(_))
    ));

    let second = store
        .for_snapshot_export("sbx_corrupt", 2, 1)
        .unwrap()
        .upload(upload(b"external object key corruption target".to_vec()))
        .await
        .unwrap();
    store
        .manifests
        .update_one(
            doc! { "sandbox_id": "sbx_corrupt", "object_reference": &second.object_reference },
            doc! { "$set": { "object_key": "cma/checkpoints/foreign/object.cma" } },
        )
        .await
        .unwrap();
    assert!(matches!(
        authority.download(&second.object_reference).await,
        Err(AdapterError::Unavailable(_))
    ));
    client.database(&database).drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn concurrent_publication_keeps_one_winner_and_cleanup_cannot_delete_it() {
    let (client, store, database) = test_store("winner").await;
    let archive = b"same archive from concurrent writers";
    let (reference, digest) = sealed(archive);
    let identity =
        ArchiveIdentity::from_input(reference.clone(), digest, archive.len() as u64).unwrap();
    let first = ManifestDoc::new("sbx_winner", &identity, DateTime::now());
    let second = ManifestDoc::new("sbx_winner", &identity, DateTime::now());
    for stage in [&first, &second] {
        super::publication::admit(&store, stage).await.unwrap();
        store
            .objects
            .upload(&stage.object_key, upload(archive.to_vec()))
            .await
            .unwrap();
    }
    let (first_result, second_result) = tokio::join!(
        super::publication::publish(&store, &first, &identity),
        super::publication::publish(&store, &second, &identity),
    );
    assert!(first_result.is_ok() || second_result.is_ok());
    let published = store
        .manifests
        .find_one(doc! { "sandbox_id": "sbx_winner", "state": "published" })
        .await
        .unwrap()
        .unwrap();
    let loser = if published.get_str("_id").unwrap() == first.id {
        &second
    } else {
        &first
    };
    assert_eq!(
        store
            .manifests
            .count_documents(doc! { "sandbox_id": "sbx_winner", "state": "published" })
            .await
            .unwrap(),
        1
    );
    store
        .cleanup_due(loser.cleanup_after.to_system_time())
        .await
        .unwrap();
    let authority = store.for_sandbox("sbx_winner").unwrap();
    assert_eq!(
        bytes(authority.download(&reference).await.unwrap())
            .await
            .unwrap(),
        archive
    );
    assert!(store
        .objects
        .download(
            &loser.object_key,
            &reference,
            &identity.sha256,
            identity.size_bytes
        )
        .await
        .is_err());
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retired_gate_refuses_replay_and_publication_before_old_manifest_cleanup() {
    let (client, store, database) = test_store("retired").await;
    let archive = b"published before retirement";
    let authority = store.for_snapshot_export("sbx_retired", 1, 1).unwrap();
    let receipt = authority.upload(upload(archive.to_vec())).await.unwrap();
    let identity = ArchiveIdentity::from_input(
        receipt.object_reference.clone(),
        receipt.sha256,
        receipt.size_bytes,
    )
    .unwrap();
    let stage = ManifestDoc::new("sbx_retired", &identity, DateTime::now());
    super::publication::admit(&store, &stage).await.unwrap();
    store
        .objects
        .upload(&stage.object_key, upload(archive.to_vec()))
        .await
        .unwrap();
    store
        .gates
        .update_one(
            doc! { "_id": "sbx_retired" },
            doc! { "$set": { "retired": true }, "$inc": { "serial": 1_i64 } },
        )
        .await
        .unwrap();
    assert!(super::publication::publish(&store, &stage, &identity)
        .await
        .is_err());
    assert!(authority.upload(upload(archive.to_vec())).await.is_err());
    assert_eq!(
        store
            .manifests
            .count_documents(doc! { "sandbox_id": "sbx_retired", "state": "published" })
            .await
            .unwrap(),
        1
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn archive_larger_than_bson_document_limit_uses_external_objects() {
    let (client, store, database) = test_store("large").await;
    let mut archive = vec![0_u8; (16 * 1024 * 1024) + 4096];
    for (index, byte) in archive.iter_mut().enumerate() {
        *byte = (index % 251) as u8;
    }
    assert_eq!(round_trip(&store, "sbx_large", &archive).await, archive);
    client.database(&database).drop().await.unwrap();
}
