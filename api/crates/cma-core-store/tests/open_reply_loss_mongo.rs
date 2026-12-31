use cma_core_store::{sandbox_storage::open_reply_loss::rules::CLAIMED_FIELD, CoreStore};
use layer3_adapter::hosted::HostedOpenReplyLoss;
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn open_reply_loss_claim_is_atomic_across_clients_and_scoped_to_an_active_sandbox() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let database = format!("cma_open_reply_loss_{}", uuid::Uuid::new_v4().simple());
    let first = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let second = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let db = first.database(&database);
    let rows = cma_kit_mongo::majority_collection::<Document>(&db, "sandboxes");
    let one = CoreStore::new(db).open_reply_loss_claim("target".into());
    let other = CoreStore::new(second.database(&database)).open_reply_loss_claim("target".into());
    assert!(!one.claim().await);
    rows
        .insert_many([
            doc! {"_id": "target", "status": "paused"},
            doc! {"_id": "untargeted", "status": "active"},
        ])
        .await
        .unwrap();
    assert!(!one.claim().await);
    rows
        .update_one(doc! {"_id": "target"}, doc! {"$set": {"status": "active"}})
        .await
        .unwrap();

    let (one_won, other_won) = tokio::join!(one.claim(), other.claim());
    assert_ne!(one_won, other_won);
    assert!(!one.claim().await);
    assert!(!other.claim().await);
    let target = rows
        .find_one(doc! {"_id": "target"})
        .await
        .unwrap()
        .unwrap();
    let untargeted = rows
        .find_one(doc! {"_id": "untargeted"})
        .await
        .unwrap()
        .unwrap();
    assert!(target.get_bool(CLAIMED_FIELD).unwrap());
    assert!(!untargeted.contains_key(CLAIMED_FIELD));
    first.database(&database).drop().await.unwrap();
}
