use super::*;

#[test]
fn retirement_prepared_filter_checks_agreement_ownership_home_release_and_arrays() {
    let filter = retirement_prepared_filter();
    assert_eq!(filter.len(), 1);
    let branches = filter.get_array("$or").unwrap();
    let docs: Vec<&Document> = branches
        .iter()
        .map(|entry| entry.as_document().unwrap())
        .collect();
    assert_eq!(docs.len(), 13);
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": { "$nin": ["claimed", "retired"] },
    }));
    for array_path in [
        "kind.0",
        "state.0",
        "record.payload.state.0",
        "record.payload.home.released.0",
        "record.ownership.owner.0",
        "record.ownership.operation_id.0",
    ] {
        assert!(
            docs.contains(&&doc! { "kind": "reservation", array_path: { "$exists": true } }),
            "missing array guard branch for {array_path}"
        );
    }
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": "claimed",
        "record.payload.state": { "$ne": "claimed" },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": "claimed",
        "record.payload.state": "claimed",
        "record.ownership.operation_id": { "$not": { "$gt": "" } },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": "claimed",
        "record.payload.state": "claimed",
        "record.ownership.owner": { "$not": { "$gt": "" } },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": "retired",
        "record.payload.state": { "$ne": "retired" },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": "retired",
        "record.ownership": { "$type": "object" },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        "state": "retired",
        "record.payload.home": { "$exists": true },
        "record.payload.home.released": { "$ne": true },
    }));
}

#[test]
fn retirement_warm_filter_checks_agreement_home_release_and_arrays() {
    let filter = retirement_warm_filter();
    assert_eq!(filter.len(), 1);
    let branches = filter.get_array("$or").unwrap();
    let docs: Vec<&Document> = branches
        .iter()
        .map(|entry| entry.as_document().unwrap())
        .collect();
    assert_eq!(docs.len(), 7);
    assert!(docs.contains(&&doc! { "state": { "$nin": ["claimed", "retired"] } }));
    for array_path in ["state.0", "record.state.0", "record.home.released.0"] {
        assert!(
            docs.contains(&&doc! { array_path: { "$exists": true } }),
            "missing array guard branch for {array_path}"
        );
    }
    assert!(docs.contains(&&doc! {
        "state": "claimed",
        "record.state": { "$ne": "claimed" },
    }));
    assert!(docs.contains(&&doc! {
        "state": "retired",
        "record.state": { "$ne": "retired" },
    }));
    assert!(docs.contains(&&doc! {
        "state": "retired",
        "record.home": { "$exists": true },
        "record.home.released": { "$ne": true },
    }));
}

pub(super) async fn assert_settlement_evidence_filters(
    db: &mongodb::Database,
    store: &MongoNativeWarmPools,
    old: &PoolTarget,
    image: &str,
) {
    let prepared_col = db.collection::<Document>("native_prepared_sandboxes");
    let warm_col = db.collection::<Document>("warm_sandboxes");
    crate::store::native_prepared::ensure_indexes(&prepared_col)
        .await
        .unwrap();
    crate::store::warm_sandboxes::ensure_indexes(&warm_col)
        .await
        .unwrap();
    prepared_col
        .insert_many([
            doc! {
                "_id": "prep-ok-claimed", "kind": "reservation", "state": "claimed",
                "record": {
                    "payload": { "state": "claimed" },
                    "ownership": { "owner": "usr_1", "operation_id": "op_1" },
                },
            },
            doc! {
                "_id": "prep-ok-retired-released", "kind": "reservation", "state": "retired",
                "record": {
                    "payload": { "state": "retired", "home": { "released": true } },
                    "ownership": mongodb::bson::Bson::Null,
                },
            },
            doc! {
                "_id": "prep-ok-retired-no-home", "kind": "reservation", "state": "retired",
                "record": {
                    "payload": { "state": "retired" },
                    "ownership": mongodb::bson::Bson::Null,
                },
            },
        ])
        .await
        .unwrap();
    warm_col
        .insert_many([
            doc! { "_id": "warm-ok-claimed", "state": "claimed", "record": { "state": "claimed" } },
            doc! {
                "_id": "warm-ok-retired-released", "state": "retired",
                "record": { "state": "retired", "home": { "released": true } },
            },
            doc! { "_id": "warm-ok-retired-no-home", "state": "retired", "record": { "state": "retired" } },
        ])
        .await
        .unwrap();
    assert_eq!(
        store.retirement_homes(old, image).await.unwrap(),
        Some(vec![])
    );
    for bad in [
        doc! { "_id": "p-disagree", "kind": "reservation", "state": "retired", "record": { "payload": { "state": "retiring" } } },
        doc! { "_id": "p-arr", "kind": "reservation", "state": ["retired"], "record": { "payload": { "state": "retired" } } },
        doc! { "_id": "p-no-owner", "kind": "reservation", "state": "claimed", "record": { "payload": { "state": "claimed" }, "ownership": mongodb::bson::Bson::Null } },
        doc! { "_id": "p-unreleased", "kind": "reservation", "state": "retired", "record": { "payload": { "state": "retired", "home": { "released": false } }, "ownership": mongodb::bson::Bson::Null } },
        doc! { "_id": "p-ret-owned", "kind": "reservation", "state": "retired", "record": { "payload": { "state": "retired" }, "ownership": { "owner": "u", "operation_id": "op" } } },
    ] {
        let id = bad.get_str("_id").unwrap().to_owned();
        prepared_col.insert_one(bad).await.unwrap();
        assert!(
            matches!(
                store.retirement_homes(old, image).await,
                Err(WarmPoolError::Unavailable)
            ),
            "prepared {id}"
        );
        prepared_col.delete_one(doc! {"_id": id}).await.unwrap();
    }
    for bad in [
        doc! { "_id": "w-disagree", "state": "retired", "record": { "state": "retiring" } },
        doc! { "_id": "w-arr", "state": ["retired"], "record": { "state": "retired" } },
        doc! { "_id": "w-unreleased", "state": "retired", "record": { "state": "retired", "home": { "released": false } } },
    ] {
        let id = bad.get_str("_id").unwrap().to_owned();
        warm_col.insert_one(bad).await.unwrap();
        assert!(
            matches!(
                store.retirement_homes(old, image).await,
                Err(WarmPoolError::Unavailable)
            ),
            "warm {id}"
        );
        warm_col.delete_one(doc! {"_id": id}).await.unwrap();
    }
}
