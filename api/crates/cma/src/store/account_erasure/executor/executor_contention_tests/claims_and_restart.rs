#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn two_replicas_racing_for_one_due_receipt_produce_one_claim() {
    let db = database().await;
    let replica_a = MongoAccountDeletionStore::open(&db).await.unwrap();
    let other = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap()
        .database(db.name());
    let replica_b = MongoAccountDeletionStore::open(&other).await.unwrap();
    let id = receipt(&replica_a, "race").await;
    let events = event_count(&db, &id).await;
    let now = layer2_core::now_rfc3339();
    let (left, right) = tokio::join!(
        replica_a.claim_due("replica-a", &now, Duration::from_secs(30)),
        replica_b.claim_due("replica-b", &now, Duration::from_secs(30)),
    );
    let mut claims = Vec::new();
    for outcome in [left, right] {
        match outcome {
            Ok(Some(claimed)) => claims.push(claimed),
            Ok(None) | Err(AccountDeletionError::Conflict) => {}
            Err(error) => panic!("unexpected claim error: {error:?}"),
        }
    }
    assert_eq!(claims.len(), 1, "exactly one replica holds the lease");
    let persisted = replica_b.get(&id).await.unwrap().unwrap();
    assert_eq!(persisted.work.lease, claims[0].work.lease);
    assert_eq!(event_count(&db, &id).await, events + 1, "one Started event");
    // A second claim before expiry loses.
    assert!(replica_a
        .claim_due(
            "replica-c",
            &layer2_core::now_rfc3339(),
            Duration::from_secs(30)
        )
        .await
        .unwrap()
        .is_none());
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_expired_lease_cannot_write_its_checkpoint_before_any_successor_claims() {
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let id = receipt(&store, "expired").await;
    let now = layer2_core::now_rfc3339;
    let claimed = store
        .claim_due("replica-a", &now(), Duration::from_secs(2))
        .await
        .unwrap()
        .unwrap();
    let lease = claimed.work.lease.clone().unwrap();
    // The checkpointed transition is computed while the lease is live.
    let mut deferred = claimed.clone();
    deferred.defer(lease.fence, &now(), &now()).unwrap();
    let events = event_count(&db, &id).await;
    tokio::time::sleep(Duration::from_millis(3_100)).await;
    // Nothing claimed it since: the receipt still names A's Running lease.
    let persisted = store.get(&id).await.unwrap().unwrap();
    assert_eq!(persisted.status, AccountDeletionStatus::Running);
    assert_eq!(persisted.step, claimed.step);
    assert_eq!(persisted.revision, claimed.revision);
    assert_eq!(persisted.work.lease, claimed.work.lease);
    let refused = store
        .commit(
            deferred,
            vec![],
            claimed.revision,
            Some(&lease.token),
            Some(ErasureCheckpoint("expired".into())),
        )
        .await;
    assert_eq!(refused, Err(AccountDeletionError::StaleFence));
    let unchanged = store.get(&id).await.unwrap().unwrap();
    assert_eq!(unchanged.revision, claimed.revision);
    assert_eq!(unchanged.work.lease, claimed.work.lease);
    assert_eq!(event_count(&db, &id).await, events);
    assert!(!present(&db, PROGRESS, id.as_str()).await);
    // The same write under an equivalent live lease commits.
    let live = store
        .claim_due("replica-a", &now(), Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    let live_lease = live.work.lease.clone().unwrap();
    let mut deferred = live.clone();
    deferred.defer(live_lease.fence, &now(), &now()).unwrap();
    store
        .commit(
            deferred,
            vec![],
            live.revision,
            Some(&live_lease.token),
            Some(ErasureCheckpoint("live".into())),
        )
        .await
        .unwrap();
    assert!(present(&db, PROGRESS, id.as_str()).await);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_superseded_worker_loses_its_checkpoint_after_real_lease_expiry() {
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let id = receipt(&store, "takeover").await;
    let now = layer2_core::now_rfc3339();
    let old = store
        .claim_due("replica-a", &now, Duration::from_secs(1))
        .await
        .unwrap()
        .unwrap();
    let old_lease = old.work.lease.clone().unwrap();
    // A computes its checkpointed transition while its lease is live.
    let mut stale = old.clone();
    stale.defer(old_lease.fence, &now, &now).unwrap();
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    let later = layer2_core::now_rfc3339();
    let new = store
        .claim_due("replica-b", &later, Duration::from_secs(30))
        .await
        .unwrap()
        .expect("an expired lease is claimable");
    let new_lease = new.work.lease.clone().unwrap();
    assert!(new_lease.fence > old_lease.fence);
    assert!(matches!(
        store
            .commit(
                stale,
                vec![],
                old.revision,
                Some(&old_lease.token),
                Some(ErasureCheckpoint("old-worker".into())),
            )
            .await,
        Err(AccountDeletionError::StaleFence | AccountDeletionError::Conflict)
    ));
    assert!(!present(&db, PROGRESS, id.as_str()).await);
    let mut current = new.clone();
    current.defer(new_lease.fence, &later, &later).unwrap();
    store
        .commit(
            current,
            vec![],
            new.revision,
            Some(&new_lease.token),
            Some(ErasureCheckpoint("new-worker".into())),
        )
        .await
        .unwrap();
    let row = db
        .collection::<Document>(PROGRESS)
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("checkpoint").unwrap(), "new-worker");
    assert_eq!(row.get_str("token").unwrap(), new_lease.token);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_restarted_composition_publishes_through_both_publication_crash_windows() {
    use crate::store::account_deletions::DRAIN_EVIDENCE;
    use tracing_subscriber::layer::SubscriberExt as _;
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let config =
        crate::config::configured_fixture(&[("CHRONO_ACCOUNT_DELETION_ENABLED", "true")]).unwrap();
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("erasure_restart_{}", uuid::Uuid::new_v4().simple());
    let stores = crate::store::MongoStores::open(
        client.clone(),
        &name,
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        Arc::new(crate::store::RetiredCheckpointStorage),
        (&config.runtime.sandbox_image, None),
    )
    .await
    .unwrap();
    let db = client.database(&name);
    // A real completing transaction committed the row; the publisher that
    // claimed it crashed before emitting, and the process restarts inside the
    // claim window.
    let (id, completed_at) = completed_receipt(&db, &stores.account_deletions).await;
    let claimed = |token: &str| {
        let at = mongodb::bson::DateTime::from_millis(
            mongodb::bson::DateTime::now().timestamp_millis() - 55_000,
        );
        doc! {"token": token, "at": at}
    };
    let evidence = db.collection::<Document>(DRAIN_EVIDENCE);
    evidence
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"claim": claimed("crashed-before-emit")}},
        )
        .await
        .unwrap();
    let composed = crate::composition::account_erasure::compose_without_issuer(
        &config,
        &stores,
        Arc::new(Runtime::default()),
        "replica-restarted",
    )
    .unwrap()
    .expect("account deletion is enabled");
    let (stop, signal) = tokio::sync::watch::channel(false);
    let handle = composed.spawn(signal);
    let wait_for = |count: usize| {
        let lines = lines.clone();
        async move {
            let deadline = std::time::Instant::now() + Duration::from_secs(45);
            while lines.drain_lines().len() < count {
                assert!(std::time::Instant::now() < deadline, "no publication");
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    };
    // The idle composition publishes once the abandoned claim expires.
    wait_for(1).await;
    let first = lines.drain_lines();
    assert_eq!(first.len(), 1);
    assert!(first[0].2.contains(&format!("receipt_id={}", id.as_str())));
    assert!(first[0]
        .2
        .ends_with(&format!("committed_at={completed_at}")));
    // A crash after emitting and before acknowledging replays the same fields.
    evidence
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"published": false, "claim": claimed("crashed-after-emit")}},
        )
        .await
        .unwrap();
    wait_for(2).await;
    let replayed = lines.drain_lines();
    assert_eq!(replayed[1], replayed[0]);
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), handle)
        .await
        .expect("the composition stops on shutdown")
        .unwrap();
    db.drop().await.unwrap();
}
