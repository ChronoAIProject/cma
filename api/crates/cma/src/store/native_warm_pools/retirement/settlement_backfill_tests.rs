//! Real-Mongo verification of settlement markers, bounded backfill, and blockers.
use super::*;
use crate::store::native_prepared::{
    tests as prep_fixtures, RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION,
};
use mongodb::bson::Bson;

fn plan_has_collscan(node: &Document) -> bool {
    if node.get_str("stage").ok() == Some("COLLSCAN") {
        return true;
    }
    [
        "queryPlan",
        "winningPlan",
        "inputStage",
        "outerStage",
        "innerStage",
        "child",
    ]
    .iter()
    .any(|k| node.get_document(k).is_ok_and(plan_has_collscan))
        || ["inputStages", "children"].iter().any(|k| {
            node.get_array(k).is_ok_and(|a| {
                a.iter()
                    .filter_map(Bson::as_document)
                    .any(plan_has_collscan)
            })
        })
}

fn stat_i64(stats: &Document, field: &str) -> i64 {
    match stats.get(field) {
        Some(Bson::Int32(v)) => i64::from(*v),
        Some(Bson::Int64(v)) => *v,
        other => panic!("expected integer stat {field}, got {other:?}"),
    }
}

async fn assert_zero_docs_ixscan(db: &mongodb::Database, collection: &str, filter: Document) {
    let explain = db
        .run_command(doc! {
            "explain": { "find": collection, "filter": filter },
            "verbosity": "executionStats",
        })
        .await
        .unwrap();
    let winning = explain
        .get_document("queryPlanner")
        .unwrap()
        .get_document("winningPlan")
        .unwrap();
    let stats = explain.get_document("executionStats").unwrap();
    assert!(!plan_has_collscan(winning), "{winning:?}");
    assert_eq!(stat_i64(stats, "nReturned"), 0, "{stats:?}");
    assert_eq!(stat_i64(stats, "totalDocsExamined"), 0, "{stats:?}");
}

fn unmarked(mut doc: Document) -> Document {
    doc.remove(RETIREMENT_SETTLED_FIELD);
    doc
}

fn retired_native_uncleaned_prepared() -> Document {
    let mut doc = unmarked(prep_fixtures::settled_retired_doc());
    doc.get_document_mut("record")
        .unwrap()
        .get_document_mut("payload")
        .unwrap()
        .get_document_mut("home")
        .unwrap()
        .get_document_mut("native_pool")
        .unwrap()
        .insert("cleaned", false);
    doc
}

fn retired_native_uncleaned_warm() -> Document {
    let mut doc = unmarked(prep_fixtures::settled_retired_warm_doc());
    doc.get_document_mut("record")
        .unwrap()
        .get_document_mut("home")
        .unwrap()
        .get_document_mut("native_pool")
        .unwrap()
        .insert("cleaned", false);
    doc
}

fn claimed_partial_receipt_prepared() -> Document {
    let mut doc = unmarked(prep_fixtures::settled_claimed_doc());
    doc.get_document_mut("record").unwrap().insert(
        "ownership",
        doc! { "owner": "owner-1", "operation_id": "op-partial-1" },
    );
    doc
}

pub(super) async fn assert_settlement_marker_and_backfill(
    db: &mongodb::Database,
    store: &MongoNativeWarmPools,
    old: &PoolTarget,
    image: &str,
) {
    let prepared_col = db.collection::<Document>(crate::store::native_prepared::COLLECTION);
    let warm_col = db.collection::<Document>("warm_sandboxes");
    crate::store::native_prepared::ensure_indexes(&prepared_col)
        .await
        .unwrap();
    crate::store::warm_sandboxes::ensure_indexes(&warm_col)
        .await
        .unwrap();

    // 1. Valid marked terminal rows are skipped via IXSCAN (0 docs examined).
    let marked_prep_claimed = prep_fixtures::settled_claimed_doc();
    let marked_prep_retired = prep_fixtures::settled_retired_doc();
    let marked_warm_retired = prep_fixtures::settled_retired_warm_doc();
    prepared_col
        .insert_many([marked_prep_claimed.clone(), marked_prep_retired.clone()])
        .await
        .unwrap();
    warm_col
        .insert_one(marked_warm_retired.clone())
        .await
        .unwrap();
    assert_zero_docs_ixscan(
        db,
        crate::store::native_prepared::COLLECTION,
        retirement_prepared_filter(),
    )
    .await;
    assert_zero_docs_ixscan(db, "warm_sandboxes", retirement_warm_filter()).await;
    assert_eq!(
        store.retirement_homes(old, image).await.unwrap(),
        Some(vec![])
    );

    // 2. Non-exact / non-int / array markers and terminal state disagreements
    // are caught via IXSCAN and hold retirement in both collections.
    for (label, mutation) in [
        ("prep-double", Bson::Double(1.0)),
        ("prep-long", Bson::Int64(1)),
        ("prep-array", Bson::Array(vec![Bson::Int32(1)])),
        ("prep-old-ver", Bson::Int32(RETIREMENT_SETTLED_VERSION + 1)),
    ] {
        let mut bad = prep_fixtures::settled_retired_doc();
        bad.insert(RETIREMENT_SETTLED_FIELD, mutation);
        let id = bad.get_str("_id").unwrap().to_owned();
        prepared_col.insert_one(bad).await.unwrap();
        assert!(
            matches!(
                store.retirement_homes(old, image).await,
                Err(WarmPoolError::Unavailable)
            ),
            "{label}"
        );
        prepared_col.delete_one(doc! { "_id": id }).await.unwrap();
    }
    let mut state_disagree = prep_fixtures::settled_retired_doc();
    state_disagree
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("payload")
        .unwrap()
        .insert("state", "retiring");
    let disagree_id = state_disagree.get_str("_id").unwrap().to_owned();
    prepared_col.insert_one(state_disagree).await.unwrap();
    assert!(matches!(
        store.retirement_homes(old, image).await,
        Err(WarmPoolError::Unavailable)
    ));
    prepared_col
        .delete_one(doc! { "_id": disagree_id })
        .await
        .unwrap();

    // 3. Partial backfill (cap=1) alongside valid marked rows AND both release
    // blockers: invalid rows stay unmarked and hold retirement across passes.
    let legacy_p1 = unmarked(prep_fixtures::settled_claimed_doc());
    let legacy_p2 = unmarked(prep_fixtures::settled_retired_doc());
    let legacy_p1_id = legacy_p1.get_str("_id").unwrap().to_owned();
    let legacy_p2_id = legacy_p2.get_str("_id").unwrap().to_owned();
    let bad_uncleaned_prep = retired_native_uncleaned_prepared();
    let bad_uncleaned_prep_id = bad_uncleaned_prep.get_str("_id").unwrap().to_owned();
    prepared_col
        .insert_many([legacy_p1, legacy_p2, bad_uncleaned_prep])
        .await
        .unwrap();

    // Pass 1 & Pass 2 (cap = 1): uncleaned native home holds retirement every
    // time and stays unmarked while valid rows may be stamped at most 1/pass.
    for _ in 0..2 {
        assert!(matches!(
            scan_with_backfill_limit(store, old, image, false, 1).await,
            Err(WarmPoolError::Unavailable)
        ));
        let persisted_bad = prepared_col
            .find_one(doc! { "_id": &bad_uncleaned_prep_id })
            .await
            .unwrap()
            .unwrap();
        assert!(!persisted_bad.contains_key(RETIREMENT_SETTLED_FIELD));
    }
    prepared_col
        .delete_one(doc! { "_id": &bad_uncleaned_prep_id })
        .await
        .unwrap();

    // Release blocker #2: claimed partial receipt (owner+operation_id only,
    // missing sandbox/workspace/agent_content profiles) AND mismatched profile
    // against plan both hold during partial backfill and stay unmarked.
    let bad_partial_claim = claimed_partial_receipt_prepared();
    let bad_partial_claim_id = bad_partial_claim.get_str("_id").unwrap().to_owned();
    prepared_col.insert_one(bad_partial_claim).await.unwrap();
    assert!(matches!(
        scan_with_backfill_limit(store, old, image, false, 1).await,
        Err(WarmPoolError::Unavailable)
    ));
    assert!(!prepared_col
        .find_one(doc! { "_id": &bad_partial_claim_id })
        .await
        .unwrap()
        .unwrap()
        .contains_key(RETIREMENT_SETTLED_FIELD));
    prepared_col
        .delete_one(doc! { "_id": &bad_partial_claim_id })
        .await
        .unwrap();

    // Without blockers, bounded passes (cap=1) mark at most ONE unmarked row
    // per pass (verified explicitly on fresh unmarked legacy rows).
    let fresh_p1 = unmarked(prep_fixtures::settled_claimed_doc());
    let fresh_p2 = unmarked(prep_fixtures::settled_retired_doc());
    let fresh_ids = [
        fresh_p1.get_str("_id").unwrap().to_owned(),
        fresh_p2.get_str("_id").unwrap().to_owned(),
    ];
    prepared_col
        .insert_many([fresh_p1, fresh_p2])
        .await
        .unwrap();
    let count_marked = |ids: &[String]| {
        let col = prepared_col.clone();
        let ids = ids.to_vec();
        async move {
            col.count_documents(doc! {
                "_id": { "$in": ids },
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
            })
            .await
            .unwrap()
        }
    };
    let before = count_marked(&[
        legacy_p1_id.clone(),
        legacy_p2_id.clone(),
        fresh_ids[0].clone(),
        fresh_ids[1].clone(),
    ])
    .await;
    assert!(matches!(
        scan_with_backfill_limit(store, old, image, false, 1)
            .await
            .unwrap(),
        RetirementScan::Ready { .. }
    ));
    let after_one = count_marked(&[
        legacy_p1_id.clone(),
        legacy_p2_id.clone(),
        fresh_ids[0].clone(),
        fresh_ids[1].clone(),
    ])
    .await;
    assert_eq!(
        after_one,
        before + 1,
        "cap=1 must stamp at most one row per pass"
    );
    for _ in 0..3 {
        assert!(matches!(
            scan_with_backfill_limit(store, old, image, false, 1)
                .await
                .unwrap(),
            RetirementScan::Ready { .. }
        ));
    }
    for id in [&legacy_p1_id, &legacy_p2_id, &fresh_ids[0], &fresh_ids[1]] {
        let row = prepared_col
            .find_one(doc! { "_id": id })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get(RETIREMENT_SETTLED_FIELD),
            Some(&Bson::Int32(RETIREMENT_SETTLED_VERSION))
        );
    }
    assert_zero_docs_ixscan(
        db,
        crate::store::native_prepared::COLLECTION,
        retirement_prepared_filter(),
    )
    .await;

    // 4. Legacy warm_sandboxes: retired native home with released=true and
    // cleaned=false holds retirement during partial backfill and stays unmarked.
    let legacy_w1 = unmarked(prep_fixtures::settled_retired_warm_doc());
    let legacy_w2 = unmarked(prep_fixtures::settled_retired_warm_doc());
    let legacy_w1_id = legacy_w1.get_str("_id").unwrap().to_owned();
    let legacy_w2_id = legacy_w2.get_str("_id").unwrap().to_owned();
    let bad_uncleaned_warm = retired_native_uncleaned_warm();
    let bad_uncleaned_warm_id = bad_uncleaned_warm.get_str("_id").unwrap().to_owned();
    warm_col
        .insert_many([legacy_w1, legacy_w2, bad_uncleaned_warm])
        .await
        .unwrap();
    assert!(matches!(
        scan_with_backfill_limit(store, old, image, false, 1).await,
        Err(WarmPoolError::Unavailable)
    ));
    assert!(!warm_col
        .find_one(doc! { "_id": &bad_uncleaned_warm_id })
        .await
        .unwrap()
        .unwrap()
        .contains_key(RETIREMENT_SETTLED_FIELD));
    warm_col
        .delete_one(doc! { "_id": &bad_uncleaned_warm_id })
        .await
        .unwrap();
    for _ in 0..2 {
        assert!(matches!(
            scan_with_backfill_limit(store, old, image, false, 1)
                .await
                .unwrap(),
            RetirementScan::Ready { .. }
        ));
    }
    for id in [&legacy_w1_id, &legacy_w2_id] {
        let row = warm_col
            .find_one(doc! { "_id": id })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get(RETIREMENT_SETTLED_FIELD),
            Some(&Bson::Int32(RETIREMENT_SETTLED_VERSION))
        );
    }
    assert_zero_docs_ixscan(db, "warm_sandboxes", retirement_warm_filter()).await;

    // 5. Concurrent transactional races: ANY mutation between transactional
    // validation and stamp — including nested BSON numeric type widening
    // (`Int64` -> `Double` inside `record`), top-level arrays, `machine`,
    // `workspace_completion_v1`, or `cleaned=false` — aborts with WriteConflict,
    // rereads from the majority view, leaves the row unmarked, and holds retirement.
    for (label, update_doc) in [
        (
            "nested-revision-double",
            doc! { "$set": { "record.payload.revision": Bson::Double(2.0) } },
        ),
        (
            "nested-revision-int32",
            doc! { "$set": { "record.payload.revision": Bson::Int32(2) } },
        ),
        (
            "cleaned-changed",
            doc! { "$set": { "record.payload.home.native_pool.cleaned": false } },
        ),
        ("machine-changed", doc! { "$set": { "machine": true } }),
        (
            "workspace-proof-changed",
            doc! { "$set": { "workspace_completion_v1": { "corrupt": true } } },
        ),
        ("revision-array", doc! { "$set": { "revision": [2_i64] } }),
        (
            "schema-array",
            doc! { "$set": { "document_schema_version": [1_i64] } },
        ),
    ] {
        let cas_doc = unmarked(prep_fixtures::settled_retired_doc());
        let cas_id = cas_doc.get("_id").unwrap().clone();
        prepared_col.insert_one(cas_doc).await.unwrap();
        let col_for_hook = prepared_col.clone();
        let id_for_hook = cas_id.clone();
        let res = settlement_backfill::stamp_prepared_with_hook(
            store,
            &cas_id,
            old,
            image,
            move || async move {
                col_for_hook
                    .update_one(doc! { "_id": id_for_hook }, update_doc)
                    .await
                    .unwrap();
            },
        )
        .await;
        assert!(
            matches!(res, Err(WarmPoolError::Unavailable)),
            "{label}: concurrent mutation must abort tx and hold retirement"
        );
        let persisted = prepared_col
            .find_one(doc! { "_id": &cas_id })
            .await
            .unwrap()
            .unwrap();
        assert!(
            !persisted.contains_key(RETIREMENT_SETTLED_FIELD),
            "{label}: concurrently mutated row must remain unmarked"
        );
        assert!(
            matches!(
                scan_with_backfill_limit(store, old, image, false, 1).await,
                Err(WarmPoolError::Unavailable)
            ),
            "{label}: subsequent retirement scan must re-validate and hold"
        );
        prepared_col
            .delete_one(doc! { "_id": cas_id })
            .await
            .unwrap();
    }
    for (label, update_doc) in [
        (
            "warm-nested-revision-double",
            doc! { "$set": { "record.revision": Bson::Double(2.0) } },
        ),
        (
            "warm-nested-revision-int32",
            doc! { "$set": { "record.revision": Bson::Int32(2) } },
        ),
        (
            "warm-cleaned-changed",
            doc! { "$set": { "record.home.native_pool.cleaned": false } },
        ),
        (
            "warm-revision-array",
            doc! { "$set": { "revision": [2_i64] } },
        ),
        (
            "warm-schema-array",
            doc! { "$set": { "document_schema_version": [1_i64] } },
        ),
    ] {
        let cas_doc = unmarked(prep_fixtures::settled_retired_warm_doc());
        let cas_id = cas_doc.get("_id").unwrap().clone();
        warm_col.insert_one(cas_doc).await.unwrap();
        let col_for_hook = warm_col.clone();
        let id_for_hook = cas_id.clone();
        let res = settlement_backfill::stamp_warm_with_hook(
            store,
            &cas_id,
            old,
            image,
            move || async move {
                col_for_hook
                    .update_one(doc! { "_id": id_for_hook }, update_doc)
                    .await
                    .unwrap();
            },
        )
        .await;
        assert!(
            matches!(res, Err(WarmPoolError::Unavailable)),
            "{label}: concurrent mutation must abort tx and hold retirement"
        );
        let persisted = warm_col
            .find_one(doc! { "_id": &cas_id })
            .await
            .unwrap()
            .unwrap();
        assert!(
            !persisted.contains_key(RETIREMENT_SETTLED_FIELD),
            "{label}: concurrently mutated warm row must remain unmarked"
        );
        assert!(
            matches!(
                scan_with_backfill_limit(store, old, image, false, 1).await,
                Err(WarmPoolError::Unavailable)
            ),
            "{label}: subsequent warm retirement scan must re-validate and hold"
        );
        warm_col.delete_one(doc! { "_id": cas_id }).await.unwrap();
    }
}
