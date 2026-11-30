use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn schema_v1_startup_creates_indexes_and_read_refuses_future_documents() {
    let seed = seeded("schema").await;
    let names = seed
        .client
        .database(&seed.database)
        .list_collection_names()
        .await
        .unwrap();
    assert!(names.iter().any(|name| name == TRIGGER_DEFINITIONS));
    assert!(names
        .iter()
        .any(|name| name == TRIGGER_DEFINITION_REVISIONS));
    assert!(seed
        .store
        .definitions
        .list_index_names()
        .await
        .unwrap()
        .contains(&"trigger_definitions_public_id".to_string()));
    seed.client.database(&seed.database).drop().await.unwrap();

    let (client, database) = database("future").await;
    let profiles = Arc::new(MongoProfileStore::open(&client, &database).await.unwrap());
    client
        .database(&database)
        .collection::<Document>(TRIGGER_DEFINITIONS)
        .insert_one(doc! { "_id": "future", "document_schema_version": 2_i64 })
        .await
        .unwrap();
    let store = MongoTriggerDefinitionStore::open(&client, &database, profiles)
        .await
        .unwrap();
    assert!(matches!(
        super::super::queries::by_id(&store, &TriggerId("future".into())).await,
        Err(TriggerStoreError::Corrupt(reason)) if reason.contains("unsupported")
    ));
    client.database(&database).drop().await.unwrap();
}
