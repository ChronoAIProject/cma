use bson::{doc, oid::ObjectId, Bson, Document};
use cma_kit_mongo::guarded::{
    check_fence, lifecycle_admission_filter, preempt_with_fence, side_write_generation_filter,
    side_write_on_terminal, side_write_with_generation, side_write_with_generation_where,
    transition_with_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
    LifecycleSchema, NestedGeneration, PreemptionOutcome, TransitionOutcome,
};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client, ClientSession, Collection,
};
use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Notify, time::timeout};

const LEASE: &str = "op_lease";
const FENCE: &str = "op_fence";
const GENERATION: &str = "generation";
const STATUS: &str = "status";

const FENCE_PATH: &str = "op_lease.op_fence";

const SCHEMA: LifecycleSchema = LifecycleSchema {
    generation: "generation",
    nested_generations: ["record.first.generation", "record.second.generation"],
    terminal: ["closed", "ended", "gone"],
};

async fn fixture() -> (Collection<Document>, ClientSession) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("set CHRONO_TEST_MONGODB_URI to a disposable replica set");
    let client = Client::with_uri_str(uri).await.expect("test MongoDB URI");
    let db = client.database(&format!("guarded_writes_{}", ObjectId::new().to_hex()));
    let coll = db.collection("lifecycle");
    let session = client.start_session().await.unwrap();
    (coll, session)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_guarded_transition_checks_then_writes_and_rereads_only_on_miss() {
    let (events, observed) = mpsc::channel();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("comment").is_ok_and(|comment| {
                matches!(comment, "lifecycle.transition" | "lifecycle.read_fence")
            }) {
                events.send(event.command).unwrap();
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let coll: Collection<Document> = client
        .database(&format!("guarded_order_{}", ObjectId::new().to_hex()))
        .collection("lifecycle");
    coll.insert_one(doc! { "_id": "resource", STATUS: "pending", LEASE: { FENCE: 7_i64 } })
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let refused = transition_with_fence(
        &SCHEMA,
        &coll,
        &mut session,
        "resource",
        7,
        "pending",
        doc! { "$set": { FENCE_PATH: 8_i64 } },
    )
    .await;
    assert!(
        matches!(refused, Err(GuardedWriteError::Invalid(detail)) if detail == "guarded mutation touches a protected lifecycle field")
    );
    assert!(observed.try_recv().is_err());

    for (fence, expected) in [
        (7, TransitionOutcome::Applied),
        (6, TransitionOutcome::StaleFence),
    ] {
        let outcome = transition_with_fence(
            &SCHEMA,
            &coll,
            &mut session,
            "resource",
            fence,
            "pending",
            doc! { "$set": { STATUS: "active" } },
        )
        .await
        .unwrap();
        assert_eq!(outcome, expected);
        let update = observed.try_recv().expect("guarded update");
        assert_eq!(update.get_str("comment").unwrap(), "lifecycle.transition");
        let update_row = update.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let filter = update_row.get_document("q").unwrap();
        assert_eq!(filter.get_str("_id").unwrap(), "resource");
        assert_eq!(filter.get_i64(FENCE_PATH).unwrap(), fence as i64);
        assert_eq!(
            update_row.get_document("u").unwrap(),
            &doc! { "$set": { STATUS: "active" } }
        );
        if expected == TransitionOutcome::StaleFence {
            let find = observed.try_recv().expect("fence reread on miss");
            assert_eq!(find.get_str("comment").unwrap(), "lifecycle.read_fence");
            assert_eq!(
                find.get_document("filter").unwrap(),
                &doc! { "_id": "resource" }
            );
            assert_eq!(
                find.get_document("projection").unwrap(),
                &doc! { "_id": 0, LEASE: 1, STATUS: 1 }
            );
            assert_eq!(
                update.get_document("lsid").unwrap(),
                find.get_document("lsid").unwrap()
            );
            assert_eq!(
                update.get_i64("txnNumber").unwrap(),
                find.get_i64("txnNumber").unwrap()
            );
        }
        assert!(observed.try_recv().is_err());
    }
    session.commit_transaction().await.unwrap();
    let stored = coll
        .find_one(doc! { "_id": "resource" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_str(STATUS).unwrap(), "active");
    assert_eq!(
        stored.get_document(LEASE).unwrap().get(FENCE),
        Some(&Bson::Int64(7))
    );
    coll.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_admission_filter_binds_the_prior_lease_status_and_revision() {
    let (coll, mut session) = fixture().await;
    let cases = [
        (
            doc! { "_id": "missing", STATUS: "ready", "revision": 7 },
            None,
            "ready",
            true,
        ),
        (
            doc! { "_id": "null", STATUS: "ready", "revision": 7, LEASE: Bson::Null },
            None,
            "ready",
            true,
        ),
        (
            doc! { "_id": "int32", STATUS: "ready", "revision": 7, LEASE: { FENCE: 4_i32 } },
            Some(4),
            "ready",
            true,
        ),
        (
            doc! { "_id": "int64", STATUS: "ready", "revision": 7, LEASE: { FENCE: 4_i64 } },
            Some(4),
            "ready",
            true,
        ),
        (
            doc! { "_id": "revision", STATUS: "ready", "revision": 8, LEASE: { FENCE: 4_i64 } },
            Some(4),
            "ready",
            false,
        ),
        (
            doc! { "_id": "successor", STATUS: "ready", "revision": 7, LEASE: { FENCE: 5_i64 } },
            Some(4),
            "ready",
            false,
        ),
        (
            doc! { "_id": "running", STATUS: "working", "revision": 7, LEASE: { FENCE: 4_i64 } },
            Some(4),
            "ready",
            false,
        ),
        (
            doc! { "_id": "terminal", STATUS: "closed", "revision": 7, LEASE: { FENCE: 4_i64 } },
            Some(4),
            "closed",
            false,
        ),
        (
            doc! { "_id": "double", STATUS: "ready", "revision": 7, LEASE: { FENCE: 4.0 } },
            Some(4),
            "ready",
            false,
        ),
        (
            doc! { "_id": "array", STATUS: "ready", "revision": 7, LEASE: { FENCE: [4_i64] } },
            Some(4),
            "ready",
            false,
        ),
        (
            doc! { "_id": "malformed", STATUS: "ready", "revision": 7, LEASE: { "op_id": "bad" } },
            None,
            "ready",
            false,
        ),
        (
            doc! { "_id": "status_array", STATUS: ["ready"], "revision": 7 },
            None,
            "ready",
            false,
        ),
    ];
    coll.insert_many(cases.iter().map(|(row, _, _, _)| row.clone()))
        .await
        .unwrap();

    session.start_transaction().await.unwrap();
    for (row, fence, status, accepted) in &cases {
        let id = row.get_str("_id").unwrap();
        let filter =
            lifecycle_admission_filter(&SCHEMA, id, *fence, status, doc! {"revision": 7}).unwrap();
        let successor = i64::try_from(fence.unwrap_or_default()).unwrap() + 1;
        let changed = coll
            .update_one(
                filter,
                doc! { "$set": { STATUS: "stopping", LEASE: { FENCE: successor } }, "$inc": { "revision": 1 } },
            )
            .session(&mut session)
            .await
            .unwrap();
        assert_eq!(changed.matched_count, u64::from(*accepted), "{id}");
    }
    session.commit_transaction().await.unwrap();

    for (mut row, fence, _, accepted) in cases {
        let stored = coll
            .find_one(doc! { "_id": row.get_str("_id").unwrap() })
            .await
            .unwrap()
            .unwrap();
        if accepted {
            let successor = i64::try_from(fence.unwrap_or_default()).unwrap() + 1;
            row.insert(STATUS, "stopping");
            row.insert("revision", 8);
            row.insert(LEASE, doc! { FENCE: successor });
        }
        assert_eq!(stored, row);
    }
    assert!(matches!(
        lifecycle_admission_filter(&SCHEMA, "invalid", Some(u64::MAX), "ready", Document::new()),
        Err(GuardedWriteError::Invalid(_))
    ));
    coll.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_transition_checks_fence_before_status_and_receipt() {
    let (coll, mut session) = fixture().await;
    coll.insert_many([
        doc! { "_id": "running", STATUS: "moving", LEASE: { FENCE: 4, "op_id": "op-1" } },
        doc! { "_id": "terminal", STATUS: "closed", LEASE: { FENCE: 5_i64, "op_id": "op-1" } },
        doc! { "_id": "idle", STATUS: "held" },
        doc! { "_id": "malformed", STATUS: "held", LEASE: { FENCE: "bad" } },
    ])
    .await
    .unwrap();

    session.start_transaction().await.unwrap();
    let mutation = doc! { "$set": { STATUS: "active" } };
    assert_eq!(
        transition_with_fence(
            &SCHEMA,
            &coll,
            &mut session,
            "running",
            4,
            "moving",
            mutation.clone()
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied
    );
    for (id, fence, status) in [
        ("running", 4, "moving"),
        ("terminal", 5, "closed"),
        ("idle", 0, "held"),
        ("missing", 4, "moving"),
    ] {
        assert_eq!(
            transition_with_fence(
                &SCHEMA,
                &coll,
                &mut session,
                id,
                fence,
                status,
                mutation.clone()
            )
            .await
            .unwrap(),
            TransitionOutcome::Superseded
        );
    }
    for (id, fence) in [("running", 3), ("running", 5), ("terminal", 4)] {
        assert_eq!(
            transition_with_fence(
                &SCHEMA,
                &coll,
                &mut session,
                id,
                fence,
                "moving",
                mutation.clone()
            )
            .await
            .unwrap(),
            TransitionOutcome::StaleFence
        );
    }
    assert!(matches!(
        transition_with_fence(
            &SCHEMA,
            &coll,
            &mut session,
            "malformed",
            4,
            "held",
            mutation.clone()
        )
        .await,
        Err(GuardedWriteError::Invalid(_))
    ));
    assert!(matches!(
        transition_with_fence(
            &SCHEMA,
            &coll,
            &mut session,
            "running",
            u64::MAX,
            "active",
            mutation
        )
        .await,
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
        ("terminal", "closed"),
        ("idle", "held"),
    ] {
        let stored = coll.find_one(doc! { "_id": id }).await.unwrap().unwrap();
        assert_eq!(stored.get_str(STATUS).unwrap(), status);
    }
    coll.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_transition_checks_lease_and_deadline_in_the_terminal_update() {
    let (coll, mut session) = fixture().await;
    let cases = [
        (
            "live",
            4_i64,
            i64::MAX,
            i64::MAX,
            TransitionOutcome::Applied,
        ),
        (
            "expired_lease",
            4,
            0,
            i64::MAX,
            TransitionOutcome::Superseded,
        ),
        (
            "expired_deadline",
            4,
            i64::MAX,
            0,
            TransitionOutcome::Superseded,
        ),
        ("successor", 5, 0, 0, TransitionOutcome::StaleFence),
    ];
    coll.insert_many(cases.iter().map(|&(id, fence, lease_until, deadline, _)| {
        doc! { "_id": id, STATUS: "moving", LEASE: {
            FENCE: fence, "lease_until_ms": lease_until, "deadline_at_ms": deadline,
        } }
    }))
    .await
    .unwrap();

    let predicate = doc! { "$expr": { "$and": [
        { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
        { "$gt": ["$op_lease.deadline_at_ms", { "$toLong": "$$NOW" }] },
    ] } };
    session.start_transaction().await.unwrap();
    for (id, _, _, _, expected) in cases {
        let outcome = transition_with_fence_where(
            &SCHEMA,
            &coll,
            &mut session,
            id,
            4,
            "moving",
            predicate.clone(),
            doc! { "$set": { STATUS: "active" } },
        )
        .await
        .unwrap();
        assert_eq!(outcome, expected, "{id}");
    }
    session.commit_transaction().await.unwrap();

    for (id, fence, lease_until, deadline, outcome) in cases {
        let stored = coll.find_one(doc! { "_id": id }).await.unwrap().unwrap();
        let status = if outcome == TransitionOutcome::Applied {
            "active"
        } else {
            "moving"
        };
        assert_eq!(
            stored,
            doc! { "_id": id, STATUS: status, LEASE: {
                FENCE: fence, "lease_until_ms": lease_until, "deadline_at_ms": deadline,
            } }
        );
    }
    coll.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_transition_requires_a_scalar_integer_fence() {
    let (coll, mut session) = fixture().await;
    let malformed = [
        doc! { "_id": "double", STATUS: "moving", LEASE: { FENCE: 4.0 } },
        doc! { "_id": "array", STATUS: "moving", LEASE: { FENCE: [4] } },
    ];
    coll.insert_many([
        malformed[0].clone(),
        malformed[1].clone(),
        doc! { "_id": "int32", STATUS: "moving", LEASE: { FENCE: 4_i32 } },
        doc! { "_id": "int64", STATUS: "moving", LEASE: { FENCE: 4_i64 } },
    ])
    .await
    .unwrap();

    session.start_transaction().await.unwrap();
    let mutation = doc! { "$set": { STATUS: "active" } };
    for original in &malformed {
        let id = original.get_str("_id").unwrap();
        let outcome = transition_with_fence(
            &SCHEMA,
            &coll,
            &mut session,
            id,
            4,
            "moving",
            mutation.clone(),
        )
        .await;
        assert!(
            matches!(outcome, Err(GuardedWriteError::Invalid(_))),
            "{id}: {outcome:?}"
        );
    }
    for id in ["int32", "int64"] {
        assert_eq!(
            transition_with_fence(
                &SCHEMA,
                &coll,
                &mut session,
                id,
                4,
                "moving",
                mutation.clone()
            )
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_side_writes_require_current_generation_and_live_status() {
    let (coll, mut session) = fixture().await;
    coll.insert_many([
        doc! { "_id": "active", STATUS: "active", GENERATION: 2 },
        doc! { "_id": "closed", STATUS: "closed", GENERATION: 2 },
        doc! { "_id": "ended", STATUS: "ended", GENERATION: 2 },
        doc! { "_id": "gone", STATUS: "gone", GENERATION: 2 },
    ])
    .await
    .unwrap();
    let mutation = doc! { "$set": { "title": "synthetic" } };
    for (id, generation, expected) in [
        ("active", 1, TransitionOutcome::Superseded),
        ("active", 2, TransitionOutcome::Applied),
        ("active", 2, TransitionOutcome::Applied),
        ("closed", 2, TransitionOutcome::Superseded),
        ("ended", 2, TransitionOutcome::Superseded),
        ("gone", 2, TransitionOutcome::Superseded),
        ("missing", 2, TransitionOutcome::Superseded),
    ] {
        assert_eq!(
            side_write_with_generation(
                &SCHEMA,
                &coll,
                &mut session,
                id,
                generation,
                mutation.clone()
            )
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_terminal_side_write_binds_the_exact_lease_and_revision() {
    use TransitionOutcome::{Applied, Superseded};

    let (coll, mut session) = fixture().await;
    let lease = doc! { FENCE: 4_i64, "worker": "fixture-worker" };
    coll.insert_many([
        doc! { "_id": "terminal", STATUS: "closed", "revision": 7_i64, LEASE: lease.clone() },
        doc! { "_id": "different-lease", STATUS: "closed", "revision": 7_i64, LEASE: { FENCE: 4_i64, "worker": "other-worker" } },
        doc! { "_id": "advanced", STATUS: "closed", "revision": 8_i64, LEASE: lease.clone() },
        doc! { "_id": "active", STATUS: "active", "revision": 7_i64, LEASE: lease.clone() },
    ])
    .await
    .unwrap();
    let mutation = doc! { "$set": { "title": "synthetic" } };
    for (id, expected) in [
        ("different-lease", Superseded),
        ("advanced", Superseded),
        ("active", Superseded),
        ("missing", Superseded),
        ("terminal", Applied),
        ("terminal", Applied),
    ] {
        let actual = side_write_on_terminal(
            &SCHEMA,
            &coll,
            &mut session,
            id,
            "closed",
            7,
            &lease,
            mutation.clone(),
        )
        .await
        .unwrap();
        assert_eq!(actual, expected, "{id}");
    }
    let stored = coll
        .find_one(doc! { "title": "synthetic" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), "terminal");
    assert_eq!(
        coll.count_documents(doc! { "title": "synthetic" })
            .await
            .unwrap(),
        1
    );
    coll.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_metadata_write_binds_nested_generation_and_caller_predicates() {
    use NestedGeneration::{First, Second};
    use TransitionOutcome::{Applied, Superseded};

    let (coll, mut session) = fixture().await;
    let rows = [
        doc! { "_id": "first", STATUS: "ready", "owner": "owner", "revision": 7, "record": { "first": { GENERATION: 4_i32 } } },
        doc! { "_id": "second", STATUS: "ready", "owner": "owner", "revision": 7, "record": { "second": { "generation": 4_i64 } } },
        doc! { "_id": "revision", STATUS: "ready", "owner": "owner", "revision": 8, "record": { "first": { GENERATION: 4_i64 } } },
        doc! { "_id": "prior-owner", STATUS: "ready", "owner": "other", "revision": 7, "record": { "first": { GENERATION: 4_i64 } } },
        doc! { "_id": "double", STATUS: "ready", "owner": "owner", "revision": 7, "record": { "first": { GENERATION: 4.0 } } },
        doc! { "_id": "array", STATUS: "ready", "owner": "owner", "revision": 7, "record": { "second": { "generation": [4_i64] } } },
        doc! { "_id": "closed", STATUS: "closed", "owner": "owner", "revision": 7, "record": { "second": { "generation": 4_i64 } } },
        doc! { "_id": "projection-only", STATUS: "ready", "owner": "owner", "revision": 7, GENERATION: 4_i64 },
    ];
    coll.insert_many(rows.clone()).await.unwrap();
    let predicate = doc! { "owner": "owner", "revision": 7 };
    let mutation = doc! { "$set": { "record.metadata": "synthetic" } };
    session.start_transaction().await.unwrap();

    for (id, field, generation, expected) in [
        ("first", First, 3, Superseded),
        ("first", Second, 4, Superseded),
        ("first", First, 4, Applied),
        ("second", Second, 4, Applied),
        ("revision", First, 4, Superseded),
        ("prior-owner", First, 4, Superseded),
        ("double", First, 4, Superseded),
        ("array", Second, 4, Superseded),
        ("closed", Second, 4, Superseded),
        ("projection-only", First, 4, Superseded),
    ] {
        let actual = side_write_with_generation_where(
            &SCHEMA,
            &coll,
            &mut session,
            id,
            field,
            generation,
            predicate.clone(),
            mutation.clone(),
        )
        .await
        .unwrap();
        assert_eq!(actual, expected, "{id}");
    }
    let segment_mutation = doc! { "$set": { "record.segment": 3_i64 } };
    let filter = side_write_generation_filter(
        &SCHEMA,
        "first",
        First,
        4,
        predicate.clone(),
        &segment_mutation,
    )
    .unwrap();
    let segment = coll
        .update_one(filter, segment_mutation)
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(segment.matched_count, 1);
    for mutation in [
        doc! { "$set": { "record": Document::new() } },
        doc! { "$set": { "record.status": "ended" } },
        doc! { "$set": { "record.op_lease": { FENCE: 99 } } },
        doc! { "$rename": { "record.metadata": "record.first.generation" } },
    ] {
        assert!(matches!(
            side_write_with_generation_where(
                &SCHEMA,
                &coll,
                &mut session,
                "first",
                First,
                4,
                predicate.clone(),
                mutation,
            )
            .await,
            Err(GuardedWriteError::Invalid(_))
        ));
    }
    session.commit_transaction().await.unwrap();

    for mut original in rows {
        let id = original.get_str("_id").unwrap().to_owned();
        let stored = coll.find_one(doc! { "_id": &id }).await.unwrap().unwrap();
        if matches!(id.as_str(), "first" | "second") {
            original
                .get_document_mut("record")
                .unwrap()
                .insert("metadata", "synthetic");
        }
        if id == "first" {
            original
                .get_document_mut("record")
                .unwrap()
                .insert("segment", 3_i64);
        }
        assert_eq!(stored, original, "{id}");
    }
    coll.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_preemption_replaces_lease_and_rolls_back_with_the_transaction() {
    let (coll, mut session) = fixture().await;
    coll.insert_many([
        doc! { "_id": "starting", STATUS: "starting", LEASE: {FENCE: 7, "op_id": "old", "old_field": true } },
        doc! { "_id": "held", STATUS: "held", LEASE: Bson::Null },
        doc! { "_id": "active", STATUS: "active" },
        doc! { "_id": "failed", STATUS: "failed", LEASE: { FENCE: 3 } },
        doc! { "_id": "closed", STATUS: "closed" },
        doc! { "_id": "ended", STATUS: "ended" },
        doc! { "_id": "gone", STATUS: "gone" },
        doc! { "_id": "overflow", STATUS: "starting", LEASE: { FENCE: i64::MAX } },
    ])
    .await
    .unwrap();

    session.start_transaction().await.unwrap();
    let lease = doc! { "op_id": "stop", FENCE: 0 };
    let mutation = doc! { "$set": { STATUS: "stopping", "related_write": true } };
    assert_eq!(
        preempt_with_fence(
            &SCHEMA,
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
            &SCHEMA,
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
    assert_eq!(
        original.get_document(LEASE).unwrap().get(FENCE),
        Some(&Bson::Int32(7))
    );
    assert_eq!(original.get_str(STATUS).unwrap(), "starting");
    assert!(!original.contains_key("related_write"));

    for (id, status, fence) in [
        ("held", "deleting", 1),
        ("active", "retiring", 1),
        ("failed", "retiring", 4),
    ] {
        assert_eq!(
            preempt_with_fence(
                &SCHEMA,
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
    for id in ["closed", "ended", "gone", "missing"] {
        assert_eq!(
            preempt_with_fence(
                &SCHEMA,
                &coll,
                &mut session,
                id,
                lease.clone(),
                mutation.clone()
            )
            .await
            .unwrap(),
            PreemptionOutcome::Superseded
        );
    }
    assert!(matches!(
        preempt_with_fence(&SCHEMA, &coll, &mut session, "overflow", lease, mutation).await,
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_preemption_cannot_replace_a_concurrently_advanced_fence() {
    let (coll, mut session) = fixture().await;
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
            &SCHEMA,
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
        &SCHEMA,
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
    assert_eq!(
        stored.get_document(LEASE).unwrap().get(FENCE),
        Some(&Bson::Int64(8))
    );
    coll.drop().await.unwrap();
}
