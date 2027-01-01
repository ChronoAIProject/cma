use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_concurrent_target_fence_caps_and_expiry_preserves_leases() {
    let (client, name, store) = database().await;
    let plan = plan();
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let (s, p) = (store.clone(), plan.clone());
        tasks.spawn(async move {
            s.reconcile_native_prepared_target(Some(&p), 2, NOW)
                .await
                .unwrap()
        });
    }
    while let Some(task) = tasks.join_next().await {
        task.unwrap();
    }
    assert_eq!(records(&store).await.len(), 2);
    let claim = store
        .claim_native_prepared_work(NOW, &lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_ne!(
        store
            .claim_native_prepared_work(NOW, &lease_deadline())
            .await
            .unwrap()
            .unwrap()
            .record
            .id,
        claim.record.id
    );
    assert!(store
        .claim_native_prepared_work(NOW, &lease_deadline())
        .await
        .unwrap()
        .is_none());
    store
        .reconcile_native_prepared_target(None, 0, NOW)
        .await
        .unwrap();
    assert!(store
        .finish_native_prepared_work(&claim, claim.record.clone(), NOW, NOW)
        .await
        .is_err());
    assert!(
        store
            .claim_native_prepared_work(NOW, &lease_deadline())
            .await
            .unwrap()
            .is_none(),
        "retirement waits original lease"
    );
    store
        .reconcile_native_prepared_target(Some(&plan), 2, EXPIRED)
        .await
        .unwrap();
    assert_eq!(
        records(&store).await.len(),
        2,
        "retirement occupies bounded capacity"
    );
    // Advance actual lease authority explicitly; a fabricated caller clock
    // must no longer steal a live reservation during this retirement fixture.
    store
        .native_prepared
        .update_many(
            doc! {"kind":"reservation"},
            doc! {"$set":{"lease_until":NOW}},
        )
        .await
        .unwrap();
    let cleanup = store
        .claim_native_prepared_work(EXPIRED, &lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cleanup.record.state, WarmSandboxState::Retiring);
    let mut retired = cleanup.record.clone();
    retired.state = WarmSandboxState::Retired;
    store
        .finish_native_prepared_work(&cleanup, retired, EXPIRED, EXPIRED)
        .await
        .unwrap();
    store
        .reconcile_native_prepared_target(Some(&plan), 2, EXPIRED)
        .await
        .unwrap();
    assert_eq!(
        records(&store)
            .await
            .iter()
            .filter(|r| r.payload.state.counts_toward_target())
            .count(),
        1
    );
    assert!(store
        .reconcile_native_prepared_target(Some(&plan), 3, NOW)
        .await
        .is_err());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_home_debt_requires_the_exact_replacement_receipt() {
    use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;

    let (client, name, store) = database().await;
    store
        .reconcile_native_prepared_target(Some(&plan()), 1, NOW)
        .await
        .unwrap();
    let ready = publish_ready(&store).await;
    let at = layer2_core::now_rfc3339();
    let claim = store
        .claim_native_prepared_work(&at, &lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.record.id, ready.payload.id);
    assert_eq!(claim.record.state, WarmSandboxState::Ready);
    assert!(
        crate::store::outbox_debts::prepared_home_release_intent(
            claim.record.home.as_deref().unwrap()
        )
        .is_some(),
        "fixture must exercise the Home debt transaction"
    );

    let mut retiring = claim.record.clone();
    retiring.state = WarmSandboxState::Retiring;
    let db = client.database(&name);
    let debts = db.collection::<Document>(OUTBOX_DEBTS);
    let debt = doc! {
        "sandbox_id": claim.record.id.as_str(),
        "op_id": format!("retire-prepared:{}", claim.record.id),
        "kind": "home_storage_release",
    };
    assert_eq!(debts.count_documents(debt.clone()).await.unwrap(), 0);
    store
        .finish_native_prepared_work(&claim, retiring.clone(), &at, &at)
        .await
        .unwrap();

    let stored = store
        .native_prepared_record(&claim.record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.payload.state, WarmSandboxState::Retiring);
    assert_eq!(stored.payload.revision, claim.record.revision + 1);
    let pending = debts.find_one(debt.clone()).await.unwrap().unwrap();
    assert_eq!(pending.get_str("status").unwrap(), "pending");

    let replay = store
        .finish_native_prepared_work(&claim, retiring, &at, &at)
        .await;
    assert!(matches!(replay, Err(SandboxStoreError::Conflict)));
    let after_replay = store
        .native_prepared_record(&claim.record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_replay.payload, stored.payload);
    assert_eq!(debts.count_documents(debt.clone()).await.unwrap(), 1);
    assert_eq!(debts.find_one(debt.clone()).await.unwrap(), Some(pending));

    // An existing Retiring reservation must not create debt on a self-loop,
    // even when its Home still has a valid release intent.
    assert_eq!(
        debts.delete_one(debt.clone()).await.unwrap().deleted_count,
        1
    );
    let at = layer2_core::now_rfc3339();
    let retained = store
        .claim_native_prepared_work(&at, &lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.record.id, claim.record.id);
    assert_eq!(retained.record.state, WarmSandboxState::Retiring);
    assert!(crate::store::outbox_debts::prepared_home_release_intent(
        retained.record.home.as_deref().unwrap()
    )
    .is_some());
    store
        .finish_native_prepared_work(&retained, retained.record.clone(), &at, &at)
        .await
        .unwrap();
    let stored = store
        .native_prepared_record(&retained.record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.payload.state, WarmSandboxState::Retiring);
    assert_eq!(stored.payload.revision, retained.record.revision + 1);
    assert_eq!(debts.count_documents(debt).await.unwrap(), 0);

    db.drop().await.unwrap();
}
