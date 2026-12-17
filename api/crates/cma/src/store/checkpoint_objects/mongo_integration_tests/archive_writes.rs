#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn historical_archive_survives_reopening_and_remains_read_only() {
    let (client, store, database) = test_store("reopen").await;
    let original = b"durable archive after process replacement";
    let manifest = seed_legacy_archive(&store, "sbx_reopen", original).await;
    drop(store);

    let reopened = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    let authority = reopened.for_sandbox("sbx_reopen").unwrap();
    for archive in [original.as_slice(), b"another archive"] {
        assert!(matches!(
            authority.upload(upload(archive.to_vec())).await,
            Err(AdapterError::Rejected(message)) if message == "historical archive access is read-only"
        ));
    }
    let downloaded = authority
        .download(&manifest.object_reference)
        .await
        .unwrap();
    assert_eq!(downloaded.sha256, manifest.sha256);
    assert_eq!(downloaded.size_bytes, original.len() as u64);
    assert_eq!(bytes(downloaded).await.unwrap(), original);
    assert_eq!(
        reopened.manifests.count_documents(doc! {}).await.unwrap(),
        1
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn ownership_is_sandbox_confined_and_purge_does_not_cross_scope() {
    let (client, store, database) = test_store("ownership").await;
    let archive = b"same independently owned archive".to_vec();
    let first = store.for_sandbox("sbx_owner_one").unwrap();
    let second = store.for_sandbox("sbx_owner_two").unwrap();
    let receipt = seed_legacy_archive(&store, "sbx_owner_one", &archive).await;

    assert!(matches!(
        second.download(&receipt.object_reference).await,
        Err(AdapterError::Rejected(_))
    ));
    let second_receipt = seed_legacy_archive(&store, "sbx_owner_two", &archive).await;
    assert_eq!(second_receipt.object_reference, receipt.object_reference);
    assert_eq!(second_receipt.sha256, receipt.sha256);
    assert_eq!(second_receipt.size_bytes, receipt.size_bytes);
    assert_ne!(second_receipt.object_key, receipt.object_key);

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
    let authority = store.for_sandbox("sbx_corrupt").unwrap();
    let first = seed_legacy_archive(&store, "sbx_corrupt", b"manifest corruption target").await;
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

    let second = seed_legacy_archive(
        &store,
        "sbx_corrupt",
        b"external object key corruption target",
    )
    .await;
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn historical_archive_larger_than_bson_document_limit_uses_external_objects() {
    let (client, store, database) = test_store("large").await;
    let mut archive = vec![0_u8; (16 * 1024 * 1024) + 4096];
    for (index, byte) in archive.iter_mut().enumerate() {
        *byte = (index % 251) as u8;
    }
    let manifest = seed_legacy_archive(&store, "sbx_large", &archive).await;
    let reader = store.for_sandbox("sbx_large").unwrap();
    let download = reader.download(&manifest.object_reference).await.unwrap();
    assert_eq!(download.sha256, manifest.sha256);
    assert_eq!(download.size_bytes, archive.len() as u64);
    assert_eq!(bytes(download).await.unwrap(), archive);
    client.database(&database).drop().await.unwrap();
}
