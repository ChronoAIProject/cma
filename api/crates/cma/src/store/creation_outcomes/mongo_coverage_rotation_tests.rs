use super::*;

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_holds_coverage_across_epoch_rotation() {
    let (store, _, today) = fixture().await;
    let owner = SubjectId::new("coverage-owner");
    let request = query(&store, &owner, Operation::Sandbox, today, &"a".repeat(32));
    let original = identity(&store, &owner, &request);
    let Begin::Acquired(fence) = store.begin(&original).await.unwrap() else {
        panic!("expected original submission fence");
    };
    store
        .records
        .update_one(
            doc! {"_id": &fence.record_id},
            doc! {"$set": {"lease_until": DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    store.settle_expired_unlinked().await.unwrap();
    let terminal = store.lookup(&original, &request).await.unwrap();
    assert!(matches!(terminal, Outcome::Refused { .. }));

    let old_key =
        doc! {"_id": format!("coverage:{}:{}", store.config.deployment, store.config.epoch)};
    let mut next = store.config.clone();
    next.epoch = "f".repeat(32);
    next.first_day = today + 1;
    let lookup = query(
        &store,
        &owner,
        Operation::Sandbox,
        today - 2,
        &"b".repeat(32),
    );
    let missing = identity(&store, &owner, &lookup);
    let unknown = Outcome::Unknown {
        reason: UnknownReason::CoverageUnavailable,
    };
    store.close_elapsed_days().await.unwrap();
    assert!(matches!(
        store.lookup(&missing, &lookup).await.unwrap(),
        Outcome::NeverReceived { .. }
    ));
    let rotated =
        CreationOutcomes::open_with_containment(store.database.clone(), next.clone(), true)
            .await
            .unwrap();

    // A successor never saw this old certificate at startup.
    store
        .records
        .update_one(
            old_key.clone(),
            doc! {"$set":{"closed_day": today-2,"admissions": -1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(rotated.lookup(&missing, &lookup).await.unwrap(), unknown);

    store
        .records
        .update_one(
            old_key.clone(),
            doc! {"$set":{"closed_day": today,"admissions": 1_i64}},
        )
        .await
        .unwrap();
    let old = CreationOutcomes::open_existing(store.database.clone(), store.config.clone(), true)
        .await
        .unwrap();
    assert!(old.coverage_held);
    assert!(old.has_pending_startup_hold());
    let hold =
        doc! {"_id":format!("coverage-hold:{}:{}", store.config.deployment, store.config.epoch)};
    assert!(store
        .records
        .find_one(hold.clone())
        .await
        .unwrap()
        .is_none());
    old.persist_startup_hold().await.unwrap();
    assert!(store.records.find_one(hold).await.unwrap().is_some());
    assert_eq!(rotated.lookup(&missing, &lookup).await.unwrap(), unknown);

    // Even a date that later passes ordinary validation cannot recertify a hold.
    store
        .records
        .update_one(old_key, doc! {"$set":{"closed_day": today-2}})
        .await
        .unwrap();
    let same_epoch_off = CreationOutcomes::open(store.database.clone(), store.config.clone())
        .await
        .unwrap();
    let successor_off = CreationOutcomes::open(store.database.clone(), next)
        .await
        .unwrap();
    assert!(same_epoch_off.coverage_held);
    assert!(!successor_off.coverage_held);
    for reader in [&store, &rotated, &same_epoch_off, &successor_off] {
        assert_eq!(reader.lookup(&missing, &lookup).await.unwrap(), unknown);
        assert_eq!(reader.lookup(&original, &request).await.unwrap(), terminal);
    }
    store.database.drop().await.unwrap();
}
