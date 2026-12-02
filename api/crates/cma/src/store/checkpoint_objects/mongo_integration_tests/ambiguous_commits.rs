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
    let mut current = active_sandbox("sbx_checkpoint_ambiguous");
    store.create_sandbox(current.clone()).await.unwrap();

    let first = stored_checkpoint(&store, &current, 1, b"first generation").await;
    publish(&store, &mut current, first.clone()).await;
    let first_key = object_key(&store, &current, &first.object_reference).await;
    let second = stored_checkpoint(&store, &current, 2, b"second generation").await;
    publish(&store, &mut current, second.clone()).await;
    let second_key = object_key(&store, &current, &second.object_reference).await;
    let third = stored_checkpoint(&store, &current, 3, b"just published generation").await;

    configure_commit_ambiguity(&admin, &app_name).await;
    let result = publish_result(&store, &current, third.clone()).await;
    disable_failpoint(&admin).await;
    current = result.unwrap();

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
