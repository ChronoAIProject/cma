//! Native MongoDB 8 evidence that receipt transitions contend correctly:
//! one transaction per checkpoint, live lease authority at the write,
//! takeover, two-replica claims and exact recovery of unknown commits.
use super::tests::{completed_receipt, event_count, present, receipt, Lines, Runtime};
use super::*;
use crate::store::account_deletions::{MongoAccountDeletionStore, PROGRESS};
use crate::store::account_erasure::tests::database;
use futures_util::TryStreamExt as _;
use layer2_core::account_deletion::{
    AccountDeletionError, AccountDeletionStatus, AccountDeletionStore,
};
use mongodb::bson::{doc, Document};

/// A database on the failpoint replica set whose client carries its own
/// application name, so failpoints touch only this client's commands.
async fn failpoint_database(prefix: &str) -> (Database, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = uuid::Uuid::new_v4().simple().to_string();
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let db = mongodb::Client::with_options(options)
        .unwrap()
        .database(&format!("{prefix}_{app}"));
    (db, app)
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn an_unknown_commit_is_recognized_only_as_its_exact_durable_transition() {
    let (db, app) = failpoint_database("ambiguous").await;
    let admin = db.client().database("admin");
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let now = layer2_core::now_rfc3339;
    // The transition commits but every acknowledgement of it is lost.
    let id = receipt(&store, "ack-lost").await;
    let claimed = store
        .claim_due("replica-a", &now(), Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    let lease = claimed.work.lease.clone().unwrap();
    let mut advanced = claimed.clone();
    let event = advanced
        .advance(lease.fence, &now(), std::collections::BTreeMap::new())
        .unwrap();
    let mut progress = checkpoint::Checkpoint::default();
    progress.counts.insert("agents".into(), 2);
    let encoded = progress.encode();
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 20_i32},
            "data": {"failCommands": ["commitTransaction"], "appName": &app,
                "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "synthetic lost acknowledgement"}},
        })
        .await
        .unwrap();
    let outcome = store
        .commit_checkpointed(
            advanced.clone(),
            vec![event],
            claimed.revision,
            Some(&lease.token),
            Some(encoded.clone()),
        )
        .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(outcome, Err(AccountDeletionError::RecoveryRequired));
    // Recovery reads only majority-durable state; wait for this commit to be
    // majority-visible on the fixture's replica set before reading it back.
    crate::store::test_visibility::majority_barrier(db.client(), db.name()).await;
    assert_eq!(store.get(&id).await.unwrap().unwrap(), advanced);
    assert!(store.committed(&advanced, Some(&encoded)).await.unwrap());
    assert!(!store
        .committed(&advanced, Some(&ErasureCheckpoint("another".into())))
        .await
        .unwrap());
    assert_eq!(store.get(&id).await.unwrap().unwrap(), advanced);
    // A's retry aborts; B's claim then leaves the same revision, event
    // sequence, Running status and step that A's retry would have.
    let competing = receipt(&store, "competing").await;
    let a = store
        .claim_due("replica-a", &now(), Duration::from_secs(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a.id, competing);
    let a_lease = a.work.lease.clone().unwrap();
    let mut retried = a.clone();
    let retry = retried
        .retry(a_lease.fence, &now(), ErasureFailureCode::Unavailable)
        .unwrap();
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["update"], "appName": &app, "errorCode": 2_i32},
        })
        .await
        .unwrap();
    let aborted = store
        .commit_checkpointed(
            retried.clone(),
            vec![retry],
            a.revision,
            Some(&a_lease.token),
            None,
        )
        .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(aborted.is_err());
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    let b = store
        .claim_due("replica-b", &now(), Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (b.revision, b.event_seq, b.status, b.step),
        (
            retried.revision,
            retried.event_seq,
            retried.status,
            retried.step
        )
    );
    crate::store::test_visibility::majority_barrier(db.client(), db.name()).await;
    assert!(!store.committed(&retried, None).await.unwrap());
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn an_open_transaction_loses_to_a_takeover_claim_on_the_receipt() {
    let (db, app) = failpoint_database("open_takeover").await;
    let admin = db.client().database("admin");
    let store_a = MongoAccountDeletionStore::open(&db).await.unwrap();
    let other =
        mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap()
            .database(db.name());
    let store_b = MongoAccountDeletionStore::open(&other).await.unwrap();
    let now = layer2_core::now_rfc3339;
    let id = receipt(&store_a, "open-takeover").await;
    let a = store_a
        .claim_due("replica-a", &now(), Duration::from_secs(2))
        .await
        .unwrap()
        .unwrap();
    let lease = a.work.lease.clone().unwrap();
    let mut deferred = a.clone();
    deferred.defer(lease.fence, &now(), &now()).unwrap();
    // A pauses inside its transaction after reading the receipt and before
    // the contested receipt write; B claims the expired lease meanwhile.
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
            "data": {"failCommands": ["update"], "appName": &app,
                "blockConnection": true, "blockTimeMS": 5_000_i32},
        })
        .await
        .unwrap();
    let (from_a, from_b) = tokio::join!(
        store_a.commit_checkpointed(
            deferred,
            vec![],
            a.revision,
            Some(&lease.token),
            Some(ErasureCheckpoint("from-a".into())),
        ),
        async {
            tokio::time::sleep(Duration::from_millis(3_000)).await;
            store_b
                .claim_due("replica-b", &now(), Duration::from_secs(30))
                .await
        },
    );
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let b = from_b.unwrap().expect("B claims while A is paused");
    assert!(
        matches!(
            from_a,
            Err(AccountDeletionError::StaleFence | AccountDeletionError::Conflict)
        ),
        "{from_a:?}"
    );
    let current = store_b.get(&id).await.unwrap().unwrap();
    assert_eq!(current.work.lease, b.work.lease);
    assert!(!present(&db, PROGRESS, id.as_str()).await);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn a_checkpoint_commits_with_its_receipt_transition_or_not_at_all() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = uuid::Uuid::new_v4().simple().to_string();
    let mut client = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    client.app_name = Some(app.clone());
    let db = mongodb::Client::with_options(client)
        .unwrap()
        .database(&format!("erasure_atomic_{app}"));
    let admin = db.client().database("admin");
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let id = receipt(&store, "atomic").await;
    let claimed = store
        .claim_due(
            "replica-a",
            &layer2_core::now_rfc3339(),
            Duration::from_secs(30),
        )
        .await
        .unwrap()
        .unwrap();
    let lease = claimed.work.lease.clone().unwrap();
    let events = event_count(&db, &id).await;
    // A real stage transition with its audit event and a resumable cursor.
    let mut advanced = claimed.clone();
    let event = advanced
        .advance(
            lease.fence,
            &layer2_core::now_rfc3339(),
            std::collections::BTreeMap::from([("sandboxes".to_owned(), 1)]),
        )
        .unwrap();
    let mut progress = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_cursor".into()],
        ..checkpoint::Checkpoint::default()
    };
    progress.counts.insert("agent_log".into(), 7);
    progress.cursor.operation = 3;
    progress.cursor.after = Some(mongodb::bson::Bson::Int32(42));
    let encoded = progress.encode();
    // Abort after the receipt write and before the progress write, then at commit.
    for (commands, mode) in [
        (vec!["update"], doc! {"skip": 1_i32}),
        (vec!["commitTransaction"], doc! {"times": 1_i32}),
    ] {
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": mode,
                "data": {"failCommands": commands.clone(), "appName": &app, "errorCode": 2_i32},
            })
            .await
            .unwrap();
        let failed = store
            .commit_checkpointed(
                advanced.clone(),
                vec![event.clone()],
                claimed.revision,
                Some(&lease.token),
                Some(encoded.clone()),
            )
            .await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert!(failed.is_err(), "{commands:?}");
        // A refused commitTransaction leaves the server transaction open until
        // it expires; end only this client's idle transaction sessions.
        let idle: Vec<Document> = admin
            .aggregate([
                doc! {"$currentOp": {"idleSessions": true, "allUsers": true}},
                doc! {"$match": {"appName": &app, "transaction": {"$exists": true}}},
            ])
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        let sessions: Vec<Document> = idle
            .iter()
            .map(|op| doc! {"id": op.get_document("lsid").unwrap().get("id").unwrap().clone()})
            .collect();
        if !sessions.is_empty() {
            admin
                .run_command(doc! {"killSessions": sessions})
                .await
                .unwrap();
        }
        let current = store.get(&id).await.unwrap().unwrap();
        assert_eq!(current.revision, claimed.revision, "{commands:?}");
        assert_eq!(current.work.lease, claimed.work.lease, "{commands:?}");
        assert_eq!(event_count(&db, &id).await, events, "{commands:?}");
        assert!(!present(&db, PROGRESS, id.as_str()).await, "{commands:?}");
    }
    // The retry publishes the receipt transition and its progress together.
    store
        .commit_checkpointed(
            advanced,
            vec![event],
            claimed.revision,
            Some(&lease.token),
            Some(encoded.clone()),
        )
        .await
        .unwrap();
    let committed = store.get(&id).await.unwrap().unwrap();
    assert!(committed.revision > claimed.revision);
    assert_eq!(committed.step, ErasureStep::RetireSandboxes);
    assert_eq!(
        event_count(&db, &id).await,
        events + 1,
        "the appended event"
    );
    let row = db
        .collection::<Document>(PROGRESS)
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("checkpoint").unwrap(), encoded.0);
    let restored = checkpoint::Checkpoint::decode(row.get_str("checkpoint").unwrap()).unwrap();
    assert_eq!(restored.sandbox_ids, vec!["sbx_cursor".to_owned()]);
    assert_eq!(restored.counts.get("agent_log"), Some(&7));
    assert_eq!(restored.cursor.operation, 3);
    assert_eq!(restored.cursor.after, Some(mongodb::bson::Bson::Int32(42)));
    assert_eq!(
        row.get_i64("receipt_revision").unwrap(),
        committed.revision as i64
    );
    db.drop().await.unwrap();
}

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
        .commit_checkpointed(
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
        .commit_checkpointed(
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
            .commit_checkpointed(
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
        .commit_checkpointed(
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
