use cma_core_store::agent_lifecycle_startup::{owner_index, scan_indexes};
use mongodb::bson::{doc, serialize_to_document, Document};

/// The index as it is sent to the server.
fn sent(index: mongodb::IndexModel) -> (Document, Document) {
    let options = index.options.map(|options| serialize_to_document(&options));
    (index.keys, options.transpose().unwrap().unwrap_or_default())
}

#[test]
fn the_operation_indexes_keep_their_keys_names_and_order() {
    assert_eq!(
        sent(owner_index()),
        (
            doc! {"owner": 1, "key": 1},
            doc! {"name": "agent_lifecycle_owner_key", "unique": true}
        )
    );
    assert_eq!(
        scan_indexes().map(sent),
        [
            (
                doc! {"status": 1, "lease_expires_at": 1, "created_at": 1},
                doc! {}
            ),
            (doc! {"status": 1, "retry_at": 1, "created_at": 1}, doc! {}),
            (
                doc! {"status": 1, "creation_fence.epoch": 1, "_id": 1},
                doc! {"name": "creation_terminal_recovery"}
            ),
        ]
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn the_lifecycle_owner_key_is_unique_only_within_an_owner() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "lifecycle_index_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let rows = database.collection::<Document>("operations");
    rows.create_index(owner_index()).await.unwrap();
    rows.insert_one(doc! {"_id": 1, "owner": "same", "key": "same"})
        .await
        .unwrap();
    let duplicate = rows
        .insert_one(doc! {"_id": 2, "owner": "same", "key": "same"})
        .await;
    rows.insert_one(doc! {"_id": 3, "owner": "different", "key": "same"})
        .await
        .unwrap();
    rows.insert_one(doc! {"_id": 4, "owner": "same", "key": "different"})
        .await
        .unwrap();
    let count = rows.count_documents(doc! {}).await.unwrap();
    database.drop().await.unwrap();
    assert!(cma_kit_mongo::transactions::is_duplicate_key(
        &duplicate.unwrap_err()
    ));
    assert_eq!(count, 3);
}
