use super::*;
use bson::oid::ObjectId;
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};
use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Notify, time::timeout};

#[test]
fn mutations_cannot_rewrite_protected_paths() {
    for mutation in [
        doc! { "$set": { "op_lease": {} } },
        doc! { "$unset": { "op_lease.op_fence": "" } },
        doc! { "$inc": { "op_lease.op_fence.child": 1 } },
        doc! { "$rename": { "other": "op_lease.op_fence" } },
        doc! { "op_lease": {} },
        doc! { "$set": ["op_lease.op_fence"] },
    ] {
        assert!(validate_mutation(&mutation, &[FENCE_PATH]).is_err());
    }
    assert!(validate_mutation(
        &doc! { "$set": { "op_lease.phase": "fencing_rollback" } },
        &[FENCE_PATH]
    )
    .is_ok());
    for path in [LEASE, STATUS, GENERATION] {
        assert!(
            validate_mutation(&doc! { "$set": { path: 4 } }, &[LEASE, STATUS, GENERATION]).is_err()
        );
    }
}

#[test]
fn stored_fences_use_nonnegative_bson_integers() {
    for fence in [Bson::Int32(4), Bson::Int64(4)] {
        assert_eq!(
            stored_fence(&doc! { LEASE: { FENCE: fence } }).unwrap(),
            Some(4)
        );
    }
    for invalid in [
        doc! { LEASE: { FENCE: -1 } },
        doc! { LEASE: { FENCE: 4.0 } },
        doc! { LEASE: {} },
        doc! { LEASE: false },
    ] {
        assert!(stored_fence(&invalid).is_err());
    }
    assert_eq!(stored_fence(&doc! { LEASE: Bson::Null }).unwrap(), None);
    assert_eq!(stored_fence(&doc! {}).unwrap(), None);
}

async fn fixture() -> Option<(Collection<Document>, ClientSession)> {
    let uri = match std::env::var("CHRONO_TEST_MONGODB_URI") {
        Ok(uri) => uri,
        Err(std::env::VarError::NotPresent)
            if std::env::var("CMA_SKIP_GUARDED_MONGO_TESTS")
                .ok()
                .as_deref()
                == Some("1") =>
        {
            eprintln!("skipping live guarded writes test via CMA_SKIP_GUARDED_MONGO_TESTS=1");
            return None;
        }
        Err(std::env::VarError::NotPresent) => panic!(
            "set CHRONO_TEST_MONGODB_URI to a disposable replica set, or explicitly opt out \
             with CMA_SKIP_GUARDED_MONGO_TESTS=1 for a run without MongoDB"
        ),
        Err(error) => panic!("invalid CHRONO_TEST_MONGODB_URI: {error}"),
    };
    let client = Client::with_uri_str(uri).await.expect("test MongoDB URI");
    let db = client.database(&format!("guarded_writes_{}", ObjectId::new().to_hex()));
    let coll = db.collection("lifecycle");
    let session = client.start_session().await.unwrap();
    Some((coll, session))
}

#[tokio::test]
async fn mongo_transition_checks_fence_before_status_and_receipt() {
    let Some((coll, mut session)) = fixture().await else {
        return;
    };
    coll.insert_many([
        doc! { "_id": "running", STATUS: "reviving", LEASE: { FENCE: 4, "op_id": "op-1" } },
        doc! { "_id": "terminal", STATUS: "retired", LEASE: { FENCE: 5_i64, "op_id": "op-1" } },
        doc! { "_id": "idle", STATUS: "paused" },
        doc! { "_id": "malformed", STATUS: "paused", LEASE: { FENCE: "bad" } },
    ])
    .await
    .unwrap();

    session.start_transaction().await.unwrap();
    let mutation = doc! { "$set": { STATUS: "active" } };
    assert_eq!(
        crate::guarded_update!(
            &coll,
            &mut session,
            "running",
            4,
            "reviving",
            mutation.clone()
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied
    );
    for (id, fence, status) in [
        ("running", 4, "reviving"),
        ("terminal", 5, "retired"),
        ("idle", 0, "paused"),
        ("missing", 4, "reviving"),
    ] {
        assert_eq!(
            transition_with_fence(&coll, &mut session, id, fence, status, mutation.clone())
                .await
                .unwrap(),
            TransitionOutcome::Superseded
        );
    }
    for (id, fence) in [("running", 3), ("running", 5), ("terminal", 4)] {
        assert_eq!(
            transition_with_fence(&coll, &mut session, id, fence, "reviving", mutation.clone())
                .await
                .unwrap(),
            TransitionOutcome::StaleFence
        );
    }
    assert!(matches!(
        transition_with_fence(
            &coll,
            &mut session,
            "malformed",
            4,
            "paused",
            mutation.clone()
        )
        .await,
        Err(GuardedWriteError::Invalid(_))
    ));
    assert!(matches!(
        transition_with_fence(&coll, &mut session, "running", u64::MAX, "active", mutation).await,
        Err(GuardedWriteError::Invalid(_))
    ));

    for (id, fence, expected) in [
        ("terminal", 4, FenceCheck::StaleFence),
        ("terminal", 5, FenceCheck::Current),
        ("idle", 0, FenceCheck::Superseded),
    ] {
        assert_eq!(
            check_fence(&coll, &mut session, id, fence).await.unwrap(),
            expected
        );
    }
    assert!(
        coll.find_one(doc! { "_id": "terminal", "op_lease.op_id": "op-1" })
            .session(&mut session)
            .await
            .unwrap()
            .is_some(),
        "an op_id-only lookup would still match"
    );
    session.commit_transaction().await.unwrap();
    for (id, status) in [
        ("running", "active"),
        ("terminal", "retired"),
        ("idle", "paused"),
    ] {
        let stored = coll.find_one(doc! { "_id": id }).await.unwrap().unwrap();
        assert_eq!(stored.get_str(STATUS).unwrap(), status);
    }
    coll.drop().await.unwrap();
}

#[tokio::test]
async fn mongo_transition_requires_a_scalar_integer_fence() {
    let Some((coll, mut session)) = fixture().await else {
        return;
    };
    let malformed = [
        doc! { "_id": "double", STATUS: "reviving", LEASE: { FENCE: 4.0 } },
        doc! { "_id": "array", STATUS: "reviving", LEASE: { FENCE: [4] } },
    ];
    coll.insert_many([
        malformed[0].clone(),
        malformed[1].clone(),
        doc! { "_id": "int32", STATUS: "reviving", LEASE: { FENCE: 4_i32 } },
        doc! { "_id": "int64", STATUS: "reviving", LEASE: { FENCE: 4_i64 } },
    ])
    .await
    .unwrap();

    session.start_transaction().await.unwrap();
    let mutation = doc! { "$set": { STATUS: "active" } };
    for original in &malformed {
        let id = original.get_str("_id").unwrap();
        let outcome =
            transition_with_fence(&coll, &mut session, id, 4, "reviving", mutation.clone()).await;
        assert!(
            matches!(outcome, Err(GuardedWriteError::Invalid(_))),
            "{id}: {outcome:?}"
        );
    }
    for id in ["int32", "int64"] {
        assert_eq!(
            transition_with_fence(&coll, &mut session, id, 4, "reviving", mutation.clone())
                .await
                .unwrap(),
            TransitionOutcome::Applied
        );
    }
    session.commit_transaction().await.unwrap();

    for original in malformed {
        let id = original.get_str("_id").unwrap();
        let stored = coll.find_one(doc! { "_id": id }).await.unwrap().unwrap();
        assert_eq!(stored, original);
    }
    for id in ["int32", "int64"] {
        let stored = coll.find_one(doc! { "_id": id }).await.unwrap().unwrap();
        assert_eq!(stored.get_str(STATUS).unwrap(), "active");
    }
    coll.drop().await.unwrap();
}

#[tokio::test]
async fn mongo_side_writes_require_current_generation_and_live_status() {
    let Some((coll, mut session)) = fixture().await else {
        return;
    };
    coll.insert_many([
        doc! { "_id": "active", STATUS: "active", GENERATION: 2 },
        doc! { "_id": "retired", STATUS: "retired", GENERATION: 2 },
        doc! { "_id": "deleted", STATUS: "deleted", GENERATION: 2 },
        doc! { "_id": "removed", STATUS: "removed", GENERATION: 2 },
    ])
    .await
    .unwrap();
    let mutation = doc! { "$set": { "title": "synthetic" } };
    for (id, generation, expected) in [
        ("active", 1, TransitionOutcome::Superseded),
        ("active", 2, TransitionOutcome::Applied),
        ("active", 2, TransitionOutcome::Applied),
        ("retired", 2, TransitionOutcome::Superseded),
        ("deleted", 2, TransitionOutcome::Superseded),
        ("removed", 2, TransitionOutcome::Superseded),
        ("missing", 2, TransitionOutcome::Superseded),
    ] {
        assert_eq!(
            side_write_with_generation(&coll, &mut session, id, generation, mutation.clone())
                .await
                .unwrap(),
            expected
        );
    }
    let stored = coll
        .find_one(doc! { "title": "synthetic" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), "active");
    assert_eq!(
        coll.count_documents(doc! { "title": "synthetic" })
            .await
            .unwrap(),
        1
    );
    coll.drop().await.unwrap();
}

#[tokio::test]
async fn mongo_preemption_replaces_lease_and_rolls_back_with_the_transaction() {
    let Some((coll, mut session)) = fixture().await else {
        return;
    };
    coll.insert_many([
        doc! { "_id": "starting", STATUS: "starting", LEASE: {FENCE: 7, "op_id": "old", "old_field": true } },
        doc! { "_id": "paused", STATUS: "paused", LEASE: Bson::Null },
        doc! { "_id": "active", STATUS: "active" },
        doc! { "_id": "failed", STATUS: "failed", LEASE: { FENCE: 3 } },
        doc! { "_id": "retired", STATUS: "retired" },
        doc! { "_id": "deleted", STATUS: "deleted" },
        doc! { "_id": "removed", STATUS: "removed" },
        doc! { "_id": "overflow", STATUS: "starting", LEASE: { FENCE: i64::MAX } },
    ])
    .await
    .unwrap();

    session.start_transaction().await.unwrap();
    let lease = doc! { "op_id": "stop", FENCE: 0 };
    let mutation = doc! { "$set": { STATUS: "stopping", "related_write": true } };
    assert_eq!(
        preempt_with_fence(
            &coll,
            &mut session,
            "starting",
            lease.clone(),
            mutation.clone()
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied { fence: 8 }
    );
    assert_eq!(
        transition_with_fence(
            &coll,
            &mut session,
            "starting",
            7,
            "starting",
            doc! { "$set": { STATUS: "ready" } }
        )
        .await
        .unwrap(),
        TransitionOutcome::StaleFence
    );
    let pending = coll
        .find_one(doc! { "_id": "starting" })
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        pending.get_document(LEASE).unwrap(),
        &doc! { "op_id": "stop", FENCE: 8_i64 }
    );
    assert_eq!(pending.get_str(STATUS).unwrap(), "stopping");
    assert!(pending.get_bool("related_write").unwrap());
    session.abort_transaction().await.unwrap();
    let original = coll
        .find_one(doc! { "_id": "starting" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored_fence(&original).unwrap(), Some(7));
    assert_eq!(original.get_str(STATUS).unwrap(), "starting");
    assert!(!original.contains_key("related_write"));

    for (id, status, fence) in [
        ("paused", "deleting", 1),
        ("active", "retiring", 1),
        ("failed", "retiring", 4),
    ] {
        assert_eq!(
            preempt_with_fence(
                &coll,
                &mut session,
                id,
                doc! { "op_id": status },
                doc! { "$set": { STATUS: status } }
            )
            .await
            .unwrap(),
            PreemptionOutcome::Applied { fence }
        );
    }
    for id in ["retired", "deleted", "removed", "missing"] {
        assert_eq!(
            preempt_with_fence(&coll, &mut session, id, lease.clone(), mutation.clone())
                .await
                .unwrap(),
            PreemptionOutcome::Superseded
        );
    }
    assert!(matches!(
        preempt_with_fence(&coll, &mut session, "overflow", lease, mutation).await,
        Err(GuardedWriteError::Invalid(_))
    ));
    assert_eq!(
        coll.count_documents(doc! { "related_write": true })
            .await
            .unwrap(),
        0
    );
    coll.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mongo_preemption_cannot_replace_a_concurrently_advanced_fence() {
    let Some((coll, mut session)) = fixture().await else {
        return;
    };
    coll.insert_one(doc! { "_id": "contended", STATUS: "starting", LEASE: { FENCE: 7 } })
        .await
        .unwrap();

    let deadline = Duration::from_secs(15);
    let read_completed = Arc::new(Notify::new());
    let (release, wait_for_winner) = mpsc::channel();
    let wait_for_winner = Mutex::new(wait_for_winner);
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback({
        let read_completed = read_completed.clone();
        move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event.command.get_str("comment").ok() == Some("lifecycle.preempt") {
                // The losing claimant has read fence seven but has yet to send its write.
                read_completed.notify_one();
                wait_for_winner
                    .lock()
                    .unwrap()
                    .recv_timeout(deadline)
                    .unwrap();
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let other = client
        .database(&coll.namespace().db)
        .collection(coll.name());
    let loser = tokio::spawn(async move {
        let mut session = client.start_session().await.unwrap();
        preempt_with_fence(
            &other,
            &mut session,
            "contended",
            doc! { "op_id": "loser" },
            doc! { "$set": { STATUS: "stopping" } },
        )
        .await
    });

    timeout(deadline, read_completed.notified()).await.unwrap();
    let winner = preempt_with_fence(
        &coll,
        &mut session,
        "contended",
        doc! { "op_id": "winner" },
        doc! { "$set": { STATUS: "deleting" } },
    )
    .await;
    release.send(()).unwrap();
    assert_eq!(winner.unwrap(), PreemptionOutcome::Applied { fence: 8 });
    assert_eq!(loser.await.unwrap().unwrap(), PreemptionOutcome::StaleFence);
    let stored = coll
        .find_one(doc! { "_id": "contended" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_str(STATUS).unwrap(), "deleting");
    assert_eq!(stored_fence(&stored).unwrap(), Some(8));
    coll.drop().await.unwrap();
}
