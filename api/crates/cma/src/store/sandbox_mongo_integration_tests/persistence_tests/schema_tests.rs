use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn reopened_store_refuses_an_unknown_document_schema_version_on_read() {
    let (client, name) = database("unknown_version").await;
    client
        .database(&name)
        .collection::<Document>(SANDBOXES)
        .insert_one(doc! { "_id": "future", "document_schema_version": 2_i64 })
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert!(matches!(
        store.get_sandbox(&SandboxId("future".into())).await,
        Err(SandboxStoreError::Corrupt(reason)) if reason.contains("unsupported")
    ));
    client.database(&name).drop().await.unwrap();
}
