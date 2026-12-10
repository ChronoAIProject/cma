use super::*;
use crate::store::native_prepared::{
    tests as prep_fixtures, RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION,
};
use mongodb::bson::Bson;

#[test]
fn retirement_prepared_filter_requires_exact_scalar_marker_and_terminal_agreement() {
    let filter = retirement_prepared_filter();
    assert_eq!(filter.len(), 1);
    let branches = filter.get_array("$or").unwrap();
    let docs: Vec<&Document> = branches
        .iter()
        .map(|entry| entry.as_document().unwrap())
        .collect();
    assert_eq!(docs.len(), 11);
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        RETIREMENT_SETTLED_FIELD: { "$ne": RETIREMENT_SETTLED_VERSION },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "state": { "$nin": ["claimed", "retired"] },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "state": "claimed",
        "record.payload.state": { "$ne": "claimed" },
    }));
    assert!(docs.contains(&&doc! {
        "kind": "reservation",
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "state": "retired",
        "record.payload.state": { "$ne": "retired" },
    }));
    for numeric_type in ["long", "double", "decimal"] {
        assert!(docs.contains(&&doc! {
            "kind": "reservation",
            RETIREMENT_SETTLED_FIELD: { "$type": numeric_type },
        }));
    }
    for array_path in [
        "kind.0",
        "retirement_settled.0",
        "state.0",
        "record.payload.state.0",
    ] {
        assert!(docs.contains(&&doc! { "kind": "reservation", array_path: { "$exists": true } }));
    }
}

#[test]
fn retirement_warm_filter_requires_exact_scalar_marker_and_terminal_agreement() {
    let filter = retirement_warm_filter();
    assert_eq!(filter.len(), 1);
    let branches = filter.get_array("$or").unwrap();
    let docs: Vec<&Document> = branches
        .iter()
        .map(|entry| entry.as_document().unwrap())
        .collect();
    assert_eq!(docs.len(), 10);
    assert!(docs.contains(&&doc! {
        RETIREMENT_SETTLED_FIELD: { "$ne": RETIREMENT_SETTLED_VERSION },
    }));
    assert!(docs.contains(&&doc! {
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "state": { "$nin": ["claimed", "retired"] },
    }));
    assert!(docs.contains(&&doc! {
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "state": "claimed",
        "record.state": { "$ne": "claimed" },
    }));
    assert!(docs.contains(&&doc! {
        RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
        "state": "retired",
        "record.state": { "$ne": "retired" },
    }));
    for numeric_type in ["long", "double", "decimal"] {
        assert!(docs.contains(&&doc! {
            RETIREMENT_SETTLED_FIELD: { "$type": numeric_type },
        }));
    }
    for array_path in ["retirement_settled.0", "state.0", "record.state.0"] {
        assert!(docs.contains(&&doc! { array_path: { "$exists": true } }));
    }
}

#[test]
fn settlement_marker_is_written_only_for_valid_terminal_rows_and_validated_on_read() {
    let ready = prep_fixtures::unsettled_ready_doc();
    assert!(!ready.contains_key(RETIREMENT_SETTLED_FIELD));
    assert!(
        crate::store::native_prepared::inspect_for_retirement(&ready)
            .unwrap()
            .backfill_cas
            .is_none()
    );
    let mut bad_ready = ready.clone();
    bad_ready.insert(RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION);
    assert!(crate::store::native_prepared::inspect_for_retirement(&bad_ready).is_err());

    for valid in [
        prep_fixtures::settled_claimed_doc(),
        prep_fixtures::settled_retired_doc(),
    ] {
        assert_eq!(
            valid.get(RETIREMENT_SETTLED_FIELD),
            Some(&Bson::Int32(RETIREMENT_SETTLED_VERSION))
        );
        assert!(
            crate::store::native_prepared::inspect_for_retirement(&valid)
                .unwrap()
                .backfill_cas
                .is_none()
        );
        let mut legacy = valid.clone();
        legacy.remove(RETIREMENT_SETTLED_FIELD);
        let cas = crate::store::native_prepared::inspect_for_retirement(&legacy)
            .unwrap()
            .backfill_cas
            .expect("unmarked valid terminal row needs backfill CAS");
        assert_eq!(cas.get("_id"), legacy.get("_id"));
        assert_eq!(
            cas.get(RETIREMENT_SETTLED_FIELD),
            Some(&Bson::Document(doc! { "$exists": false }))
        );
        let exprs = cas
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap();
        assert!(exprs.contains(&Bson::Document(
            doc! { "$eq": [{ "$type": "$revision" }, "long"] }
        )));
        assert!(exprs.contains(&Bson::Document(
            doc! { "$eq": [{ "$type": "$document_schema_version" }, "long"] }
        )));
        assert!(exprs.contains(&Bson::Document(
            doc! { "$eq": [{ "$type": "$machine" }, "missing"] }
        )));
        assert!(exprs.contains(&Bson::Document(
            doc! { "$eq": [{ "$type": "$workspace_completion_v1" }, "missing"] }
        )));
        for bad_marker in [
            Bson::Int32(RETIREMENT_SETTLED_VERSION + 1),
            Bson::Int64(i64::from(RETIREMENT_SETTLED_VERSION)),
            Bson::Double(f64::from(RETIREMENT_SETTLED_VERSION)),
            Bson::Array(vec![Bson::Int32(RETIREMENT_SETTLED_VERSION)]),
            Bson::Boolean(true),
            Bson::Null,
        ] {
            let mut tampered = valid.clone();
            tampered.insert(RETIREMENT_SETTLED_FIELD, bad_marker);
            assert!(crate::store::native_prepared::inspect_for_retirement(&tampered).is_err());
        }
    }

    let warm = prep_fixtures::settled_retired_warm_doc();
    assert_eq!(
        warm.get(RETIREMENT_SETTLED_FIELD),
        Some(&Bson::Int32(RETIREMENT_SETTLED_VERSION))
    );
    let mut warm_legacy = warm.clone();
    warm_legacy.remove(RETIREMENT_SETTLED_FIELD);
    assert!(
        crate::store::warm_sandboxes::inspect_for_retirement(&warm_legacy)
            .unwrap()
            .backfill_cas
            .is_some()
    );
    for bad_marker in [
        Bson::Int32(RETIREMENT_SETTLED_VERSION + 1),
        Bson::Int64(1),
        Bson::Double(1.0),
        Bson::Array(vec![Bson::Int32(1)]),
    ] {
        let mut tampered = warm.clone();
        tampered.insert(RETIREMENT_SETTLED_FIELD, bad_marker);
        assert!(crate::store::warm_sandboxes::inspect_for_retirement(&tampered).is_err());
    }
}

pub(super) async fn assert_settlement_evidence_filters(
    db: &mongodb::Database,
    store: &MongoNativeWarmPools,
    old: &PoolTarget,
    image: &str,
) {
    super::settlement_backfill_tests::assert_settlement_marker_and_backfill(db, store, old, image)
        .await;
}
