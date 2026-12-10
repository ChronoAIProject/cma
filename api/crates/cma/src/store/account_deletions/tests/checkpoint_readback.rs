use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn exact_readback_distinguishes_missing_and_malformed_progress() {
    let (_, db, store) = fixture().await;
    let receipt = store
        .request(&SubjectId::new("owner"), "readback", NOW)
        .await
        .unwrap();
    let expected = ErasureCheckpoint("expected-progress".into());
    let rows = db.collection::<Document>(PROGRESS);
    assert!(!store.committed(&receipt, Some(&expected)).await.unwrap());

    rows.insert_one(doc! { "_id": receipt.id.as_str(), "checkpoint": "other",
    "receipt_revision": i64::try_from(receipt.revision).unwrap() })
        .await
        .unwrap();
    assert!(!store.committed(&receipt, Some(&expected)).await.unwrap());
    for corruption in [
        doc! {"$set": {"checkpoint": 7_i64}},
        doc! {"$set": {"checkpoint": expected.0.as_str(), "receipt_revision": "bad"}},
        doc! {"$unset": {"receipt_revision": ""}},
    ] {
        rows.update_one(doc! {"_id": receipt.id.as_str()}, corruption)
            .await
            .unwrap();
        assert_eq!(
            store.committed(&receipt, Some(&expected)).await,
            Err(AccountDeletionError::Invalid)
        );
    }
    db.drop().await.unwrap();
}
