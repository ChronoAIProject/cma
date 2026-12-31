use super::fixtures::{create, database, owner, service, Blobs};
use super::test_hooks::TestHooks;
use cma_documents::{
    document_artifacts::DocumentError,
    mongo_store::{MongoDocumentStore, COLLECTION},
};
use mongodb::bson::{doc, Document};
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_source_commits_require_a_ready_baseline_before_put() {
    let database = database().await;
    let store = MongoDocumentStore::new(database.clone(), Arc::new(TestHooks));
    let enabled = store.with_source_commits(true);
    let blobs = Arc::new(Blobs::default());
    let owner = owner();
    for quotas in [false, true] {
        assert_eq!(
            service(&enabled, blobs.clone(), quotas)
                .create(&owner, "source", create())
                .await,
            Err(DocumentError::Unavailable)
        );
    }
    let quota = enabled.quota(true);
    quota
        .prepare(&uuid::Uuid::new_v4().to_string())
        .await
        .unwrap();
    assert_eq!(
        service(&enabled, blobs.clone(), true)
            .create(&owner, "source", create())
            .await,
        Err(DocumentError::Unavailable)
    );
    assert!(blobs.is_empty().await);
    assert_eq!(
        database
            .collection::<Document>(COLLECTION)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    database.drop().await.unwrap();
}
