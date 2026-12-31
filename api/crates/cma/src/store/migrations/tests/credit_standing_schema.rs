use super::{apply_indexes, doc, expire, fixture, identity, ledger, Document, Step};

const COLLECTION: &str = "account_credit_standing";

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn credit_standing_migration_resumes_with_the_exact_indexes() {
    let (client, database, _) = fixture().await;
    let step = Step::parse("am-account-credit-standing-v1").unwrap();
    assert_eq!(step, Step::CreditStanding);
    let ledger = ledger::Ledger::for_step(client, database.clone(), step);
    let pending = step.inspect(&database).await.unwrap();
    let expected = [
        (
            "credit_standing_erase_payer",
            doc! {"_id.payer": 1, "_id": 1},
        ),
        (
            "credit_standing_pending_payer_page",
            doc! {"_id.issuer": 1, "_id.service": 1, "pending_refresh": 1, "_id.payer": 1},
        ),
        (
            "credit_standing_low_payer_page",
            doc! {"_id.issuer": 1, "_id.service": 1, "standing.last.low": 1, "_id.payer": 1},
        ),
    ];
    assert_eq!(pending.len(), expected.len());
    for ((collection, index), (name, keys)) in pending.iter().zip(expected) {
        assert_eq!(*collection, COLLECTION);
        assert_eq!(index, &doc! {"name": name, "key": &keys});
        assert!(index.get_document("key").unwrap().iter().eq(keys.iter()));
    }
    assert!(database.list_collection_names().await.unwrap().is_empty());

    ledger.initialize().await.unwrap();
    ledger.claim(&identity()).await.unwrap();
    let (collection, index) = pending[0].clone();
    assert!(step.create(&database, collection, index).await.unwrap());
    assert_eq!(step.inspect(&database).await.unwrap(), pending[1..]);
    expire(&database).await;
    let applied = apply_indexes(&ledger, &database, &identity())
        .await
        .unwrap();
    assert_eq!(applied["outcome"], "completed");
    assert_eq!(applied["created_indexes"], 2);
    assert!(step.inspect(&database).await.unwrap().is_empty());
    assert_eq!(
        apply_indexes(&ledger, &database, &identity())
            .await
            .unwrap()["outcome"],
        "already_completed"
    );
    assert_eq!(
        database
            .collection::<Document>(COLLECTION)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    let mut collections = database.list_collection_names().await.unwrap();
    collections.sort_unstable();
    assert_eq!(collections, [COLLECTION, ledger::COLLECTION]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn credit_standing_migration_refuses_a_reordered_index() {
    let (client, database, _) = fixture().await;
    let step = Step::CreditStanding;
    let ledger = ledger::Ledger::for_step(client, database.clone(), step);
    let wrong = doc! {
        "name": "credit_standing_pending_payer_page",
        "key": {"_id.issuer": 1, "_id.payer": 1, "_id.service": 1, "pending_refresh": 1},
    };
    database
        .run_command(doc! {"createIndexes": COLLECTION, "indexes": [wrong]})
        .await
        .unwrap();

    assert_eq!(
        step.inspect(&database).await.unwrap_err(),
        "index key or option drift"
    );
    assert_eq!(
        apply_indexes(&ledger, &database, &identity())
            .await
            .unwrap_err(),
        "index key or option drift"
    );
    assert!(!ledger.completed().await.unwrap());
    let mut names = database
        .collection::<Document>(COLLECTION)
        .list_index_names()
        .await
        .unwrap();
    names.sort_unstable();
    assert_eq!(names, ["_id_", "credit_standing_pending_payer_page"]);
    database.drop().await.unwrap();
}
