use super::*;

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!("cma_floor_{}", uuid::Uuid::new_v4().simple()))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_queries_cap_the_same_indexed_rows_and_detect_present_null() {
    let database = database().await;
    let filter = doc! {TIMEOUT_FIELD: {"$exists": true}};
    let probe = || any(&database, "agents", filter.clone(), Index::TurnTimeout);
    assert!(!probe().await.unwrap());
    database.create_collection("agents").await.unwrap();
    assert!(!probe().await.unwrap());
    let agents = database.collection::<Document>("agents");
    agents
        .insert_many((0..LEGACY_LIMIT - 1).map(|id| doc! {"_id": id}))
        .await
        .unwrap();
    assert!(!probe().await.unwrap());
    let last = LEGACY_LIMIT - 1;
    agents
        .insert_one(doc! {"_id": last, "record": {"conversation": {"turn_timeout": null}}})
        .await
        .unwrap();
    assert!(probe().await.unwrap());
    agents
        .update_one(doc! {"_id": last}, doc! {"$unset": {TIMEOUT_FIELD: ""}})
        .await
        .unwrap();
    assert!(!probe().await.unwrap());
    agents.insert_one(doc! {"_id": LEGACY_LIMIT}).await.unwrap();
    assert!(
        matches!(probe().await, Err(StoreError::Unavailable(message)) if message.contains(MIGRATION))
    );
    agents
        .insert_one(doc! {"_id": -1, "record": {"conversation": {"turn_timeout": null}}})
        .await
        .unwrap();
    assert!(probe().await.unwrap());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn verifies_sparse_indexes_and_refuses_a_drifted_definition() {
    let database = database().await;
    let specs = inspect(&database).await.unwrap();
    assert_eq!(specs.len(), 5);
    for (collection, definition) in specs {
        assert!(create(&database, collection, definition.clone())
            .await
            .unwrap());
        assert!(!create(&database, collection, definition).await.unwrap());
    }
    assert!(inspect(&database).await.unwrap().is_empty());

    let agents = database.collection::<Document>("agents");
    let version = doc! {VERSION_FIELD: 2_i64};
    let timeout = doc! {TIMEOUT_FIELD: {"$exists": true}};
    agents
        .insert_many((0..1_000).map(|id| doc! {"_id": id, VERSION_FIELD: 1_i64}))
        .await
        .unwrap();
    for (filter, index) in [
        (version.clone(), Index::Versions),
        (timeout.clone(), Index::TurnTimeout),
    ] {
        assert!(!any(&database, "agents", filter, index).await.unwrap());
    }
    agents
        .insert_one(doc! {"_id": 1_000, VERSION_FIELD: 2_i64,
        "record": {"conversation": {"turn_timeout": null}}})
        .await
        .unwrap();
    for (filter, index) in [
        (version, Index::Versions),
        (timeout.clone(), Index::TurnTimeout),
    ] {
        assert!(any(&database, "agents", filter, index).await.unwrap());
    }

    let mut drift = definition("agents", Index::TurnTimeout);
    let name = drift.get_str("name").unwrap().to_owned();
    agents.drop_index(name).await.unwrap();
    drift.remove("sparse");
    database
        .run_command(doc! {"createIndexes": "agents", "indexes": [drift]})
        .await
        .unwrap();
    assert!(matches!(
        any(&database, "agents", timeout, Index::TurnTimeout).await,
        Err(StoreError::Unavailable(_))
    ));
    database.drop().await.unwrap();
}
