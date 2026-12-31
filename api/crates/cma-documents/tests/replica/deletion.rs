use super::fixtures::{create, database, owner, service, Blobs};
use super::quota_baseline::{activate, quota_rows, usage};
use super::source_commit::reservation;
use super::test_hooks::TestHooks;
use cma_documents::{
    document_artifacts::{
        digest, DocumentDeletionReceipt, DocumentError, DocumentQuotaStore, DocumentStore,
        DocumentTombstone,
    },
    mongo_store::MongoDocumentStore,
};
use mongodb::bson::doc;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_deletion_missing_live_revision_aborts_owner_fence() {
    let database = database().await;
    let rows = quota_rows(&database);
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database).await;
    let service = service(&store, Arc::new(Blobs::default()), true);
    let created = service.create(&owner(), "create", create()).await.unwrap();
    let hash = digest(b"owner");
    let owner_key = format!("owner:{hash}");
    let before = rows
        .find_one(doc! {"_id": &owner_key})
        .await
        .unwrap()
        .unwrap();
    let prior = DocumentTombstone {
        owner_hash: hash,
        request_hash: digest(b"delete"),
        expected_revision: 2,
        receipt: DocumentDeletionReceipt {
            id: created.id.clone(),
            revision: 3,
            deleted_at: created.updated_at,
        },
    };
    assert!(!store.delete("owner", &prior).await.unwrap());
    assert_eq!(
        store
            .get(&created.id)
            .await
            .unwrap()
            .unwrap()
            .metadata
            .revision,
        1
    );
    assert_eq!(
        rows.find_one(doc! {"_id": &owner_key}).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        rows.count_documents(doc! {"kind": "deletion"})
            .await
            .unwrap(),
        0
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_deletion_fences_metadata_and_preserves_the_charged_reclaim_obligation() {
    let database = database().await;
    let rows = quota_rows(&database);
    let store =
        MongoDocumentStore::new(database.clone(), Arc::new(TestHooks)).with_source_commits(true);
    store.ensure_indexes().await.unwrap();
    let quota = store.quota(true);
    activate(&quota, &database).await;
    let blobs = Arc::new(Blobs::default());
    let service = service(&store, blobs.clone(), true).with_deletion_enabled(true);
    let owner = owner();
    let doc = service.create(&owner, "create", create()).await.unwrap();
    let before = usage(&rows, "owner").await;
    let live = store.get(&doc.id).await.unwrap().unwrap();
    let (left, right) = tokio::join!(
        service.delete(&owner, &doc.id, "delete", 1),
        service.delete(&owner, &doc.id, "delete", 1)
    );
    assert_eq!(left.unwrap(), right.unwrap());
    let tombstone = store.tombstone(&doc.id).await.unwrap().unwrap();
    assert_eq!(tombstone.receipt.revision, 2);
    assert!(store.get(&doc.id).await.unwrap().is_none());
    assert!(!store.insert(&live).await.unwrap());
    assert_eq!(usage(&rows, "owner").await, before);
    assert_eq!(
        quota.reserve(&reservation(&doc.id, "new source")).await,
        Err(DocumentError::NotFound)
    );
    let pending = rows
        .find_one(doc! {"_id": format!("deletion:{}:{}", tombstone.owner_hash, doc.id)})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        pending.get_str("request_hash").unwrap(),
        tombstone.request_hash
    );
    assert!(
        blobs
            .contains_key(&reservation(&doc.id, "original").object_key())
            .await
    );
    database.drop().await.unwrap();
}
