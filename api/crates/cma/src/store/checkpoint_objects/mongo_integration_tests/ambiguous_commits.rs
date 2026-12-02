#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn ambiguous_publication_reconciles_without_losing_the_new_archive() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("test requires a failpoint-enabled MongoDB replica set");
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app_name = format!("cma-checkpoint-retention-{suffix}");
    let database = format!("cma_checkpoint_retention_{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &database).await.unwrap();
    let mut current =
        frozen_publication::checkpoint_publication_sandbox("sbx_checkpoint_ambiguous");
    store.create_sandbox(current.clone()).await.unwrap();

    let first = stored_checkpoint(&store, &current, 1, b"first generation").await;
    publish(&store, &mut current, first.clone()).await;
    let first_key = object_key(&store, &current, &first.object_reference).await;
    let second = stored_checkpoint(&store, &current, 2, b"second generation").await;
    publish(&store, &mut current, second.clone()).await;
    let second_key = object_key(&store, &current, &second.object_reference).await;
    let third = stored_checkpoint(&store, &current, 3, b"just published generation").await;

    let mutation = frozen_publication::prepare(&store, &current, third.clone()).await;
    let expected = mutation.sandbox.clone();
    configure_commit_ambiguity(&admin, &app_name).await;
    let result = store.publish_sandbox_checkpoint(mutation).await;
    disable_failpoint(&admin).await;
    result.unwrap();
    current = store.get_sandbox(&current.id).await.unwrap().unwrap();
    assert_eq!(current, expected);

    store
        .checkpoint_objects
        .cleanup_due(std::time::SystemTime::now())
        .await
        .unwrap();
    assert_archive_absent(&store, &current, &first.object_reference, &first_key).await;
    assert_archive_absent(&store, &current, &second.object_reference, &second_key).await;
    assert_archive_present(&store, &current, &third.object_reference).await;
    assert_eq!(current.lifecycle.checkpoints.latest, Some(third));
    assert!(current.lifecycle.checkpoints.previous.is_none());
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn ambiguous_historical_purge_reconciles_the_exact_tombstone() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app_name = format!("cma-archived-stage-purge-{suffix}");
    let database = format!("cma_checkpoint_purge_{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoCheckpointObjectStore::open(&client, &database)
        .await
        .unwrap();
    let archive = b"unconfirmed historical upload";
    let (reference, sha256) = sealed(archive);
    let identity = ArchiveIdentity::from_input(reference, sha256, archive.len() as u64).unwrap();
    let stage = ManifestDoc::new("sbx_ambiguous_historical", &identity, DateTime::now());
    seed_manifest(&store, &stage).await;
    store
        .objects
        .upload(&stage.object_key, upload(archive.to_vec()))
        .await
        .unwrap();

    configure_commit_ambiguity(&admin, &app_name).await;
    let purged = store.purge_sandbox(&stage.sandbox_id).await;
    disable_failpoint(&admin).await;
    purged.unwrap();

    let key = doc! {"_id": &stage.id};
    let tombstone = store
        .tombstones
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tombstone.get_str("_id").unwrap(), stage.id);
    assert_eq!(tombstone.get_str("object_key").unwrap(), stage.object_key);
    assert!(store.manifests.find_one(key).await.unwrap().is_none());
    client.database(&database).drop().await.unwrap();
}
