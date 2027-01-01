use bson::{doc, Document};
use cma_kit_mongo::guarded::LifecycleSchema;

const SCHEMA: LifecycleSchema = LifecycleSchema {
    generation: "generation",
    nested_generations: ["record.first.generation", "record.second.generation"],
    terminal: ["closed", "ended", "gone"],
};

#[test]
fn guarded_errors_keep_the_display_and_original_source() {
    use cma_kit_mongo::guarded::GuardedWriteError;
    use std::error::Error;

    let invalid = GuardedWriteError::Invalid(" synthetic invalid detail ".into());
    assert_eq!(invalid.to_string(), " synthetic invalid detail ");
    assert!(invalid.source().is_none());

    let driver = mongodb::error::Error::custom("synthetic driver detail");
    let detail = driver.to_string();
    let mongo = GuardedWriteError::from(driver);
    assert_eq!(mongo.to_string(), detail);
    let GuardedWriteError::Mongo(original) = &mongo else {
        panic!("conversion must retain the original driver error");
    };
    let observed = mongo
        .source()
        .and_then(|error| error.downcast_ref::<mongodb::error::Error>())
        .unwrap();
    assert!(std::ptr::eq(observed, original));
}

#[test]
fn guarded_filters_preserve_exact_predicates() {
    use cma_kit_mongo::guarded::{
        lifecycle_admission_filter, side_write_generation_filter, NestedGeneration,
    };

    assert_eq!(
        lifecycle_admission_filter(&SCHEMA, "second", None, "queued", doc! {}).unwrap(),
        doc! {
            "_id": "second",
            "$and": [
                { "status": "queued" },
                { "status": { "$nin": ["closed", "ended", "gone"] } },
            ],
            "$expr": { "$and": [
                { "$eq": [{ "$type": "$status" }, "string"] },
                { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] },
            ] },
        }
    );
    assert_eq!(
        lifecycle_admission_filter(
            &SCHEMA,
            "second",
            Some(0),
            "queued",
            doc! { "owner": "fixture", "revision": 7_i64 },
        )
        .unwrap(),
        doc! {
            "_id": "second",
            "$and": [
                { "status": "queued" },
                { "status": { "$nin": ["closed", "ended", "gone"] } },
                { "owner": "fixture", "revision": 7_i64 },
            ],
            "op_lease.op_fence": 0_i64,
            "$expr": { "$and": [
                { "$eq": [{ "$type": "$status" }, "string"] },
                { "$in": [{ "$type": "$op_lease.op_fence" }, ["int", "long"]] },
            ] },
        }
    );
    for (field, path, expression) in [
        (
            NestedGeneration::First,
            "record.first.generation",
            "$record.first.generation",
        ),
        (
            NestedGeneration::Second,
            "record.second.generation",
            "$record.second.generation",
        ),
    ] {
        assert_eq!(
            side_write_generation_filter(
                &SCHEMA,
                "record-id",
                field,
                i64::MAX as u64,
                doc! { "owner": "fixture" },
                &doc! { "$set": { "record.detail": "kept" } },
            )
            .unwrap(),
            doc! {
                "_id": "record-id",
                path: i64::MAX,
                "$and": [
                    { "status": { "$nin": ["closed", "ended", "gone"] } },
                    { "owner": "fixture" },
                ],
                "$expr": { "$and": [
                    { "$eq": [{ "$type": "$status" }, "string"] },
                    { "$in": [{ "$type": expression }, ["int", "long"]] },
                ] },
            }
        );
    }
}

#[test]
fn every_protected_field_is_compared() {
    use cma_kit_mongo::guarded::{side_write_generation_filter, NestedGeneration};

    let write = |mutation: Document| {
        side_write_generation_filter(
            &SCHEMA,
            "record-id",
            NestedGeneration::First,
            1,
            doc! {},
            &mutation,
        )
    };
    for field in [
        "op_lease",
        "status",
        SCHEMA.generation,
        "record.op_lease",
        "record.status",
        SCHEMA.nested_generations[0],
        SCHEMA.nested_generations[1],
    ] {
        for mutation in [
            doc! { "$set": { field: 1 } },
            doc! { "$set": { "record.detail": 1, field: 1 } },
            doc! { "$set": { "record.detail": 1 }, "$unset": { field: "" } },
            doc! { "$rename": { "record.detail": field } },
        ] {
            let refusal = write(mutation).unwrap_err().to_string();
            assert_eq!(
                refusal,
                "guarded mutation touches a protected lifecycle field"
            );
        }
    }
    assert!(write(doc! { "$set": { "record.detail": 1 } }).is_ok());
}

#[test]
fn guarded_refusals_preserve_error_order() {
    use cma_kit_mongo::guarded::{
        side_write_generation_filter, GuardedWriteError, NestedGeneration,
    };
    use std::error::Error;

    let filter = |generation, mutation: Document| {
        side_write_generation_filter(
            &SCHEMA,
            "record-id",
            NestedGeneration::First,
            generation,
            doc! {},
            &mutation,
        )
    };
    let assert_refusal = |result: Result<Document, GuardedWriteError>, expected| {
        let error = result.unwrap_err();
        assert_eq!(error.to_string(), expected);
        assert!(matches!(&error, GuardedWriteError::Invalid(detail) if detail == expected));
        assert!(error.source().is_none());
    };
    assert_refusal(
        filter(i64::MAX as u64 + 1, doc! { "not_an_operator": true }),
        "record.first.generation exceeds the BSON integer range",
    );
    assert_refusal(
        filter(
            1,
            doc! { "not_an_operator": false, "$rename": { "record.detail": "status" } },
        ),
        "expected an update document",
    );
    assert_refusal(
        filter(
            1,
            doc! { "not_an_operator": {}, "$rename": { "record.detail": "status" } },
        ),
        "expected an update operator",
    );
    for mutation in [
        doc! { "$set": { "record": { "detail": "replacement" } } },
        doc! { "$unset": { "record.status.state": "" } },
        doc! { "$rename": { "record.detail": "record.second.generation" } },
    ] {
        assert_refusal(
            filter(1, mutation),
            "guarded mutation touches a protected lifecycle field",
        );
    }
    assert!(filter(
        1,
        doc! { "$rename": { "record.detail": "record.status_note" } }
    )
    .is_ok());
    assert!(filter(1, doc! { "$set": { "record.detail": "record.status" } }).is_ok());

    let driver = mongodb::error::Error::custom("fixture write error");
    let expected = driver.to_string();
    let error = GuardedWriteError::from(driver);
    assert_eq!(error.to_string(), expected);
    assert_eq!(error.source().unwrap().to_string(), expected);
}

#[test]
fn a_planned_takeover_compares_the_stored_fence_and_takes_the_next() {
    use cma_kit_mongo::guarded::{planned_preemption, stored_fence, GuardedWriteError};

    let lease = doc! { "op_id": "next", "op_fence": 1_i64 };
    let statuses = ["closed", "ended", "gone"];
    for (row, current, fence) in [
        (doc! {}, None, 1_i64),
        (doc! { "op_lease": null }, None, 1),
        // A row at fence zero is taken only at zero, never as a row without a lease.
        (doc! { "op_lease": { "op_fence": 0_i64 } }, Some(0), 1),
        (doc! { "op_lease": { "op_fence": 4_i32 } }, Some(4_i64), 5),
        (doc! { "op_lease": { "op_fence": 4_i64 } }, Some(4), 5),
    ] {
        assert_eq!(stored_fence(&row).unwrap(), current);
        let taken = doc! { "op_id": "next", "op_fence": fence };
        for (mutation, update) in [
            (
                doc! { "$set": { "status": "closed" } },
                doc! { "$set": { "status": "closed", "op_lease": taken.clone() } },
            ),
            (
                doc! { "$inc": { "n": 1 } },
                doc! { "$inc": { "n": 1 }, "$set": { "op_lease": taken.clone() } },
            ),
        ] {
            let planned =
                planned_preemption(&SCHEMA, "record", current, lease.clone(), mutation).unwrap();
            assert_eq!(planned.fence, fence as u64);
            assert_eq!(planned.update, update);
            assert_eq!(
                planned.filter,
                doc! { "_id": "record", "op_lease.op_fence": current, "status": { "$nin": statuses } }
            );
        }
    }
    for row in [
        doc! { "op_lease": "held" },
        doc! { "op_lease": {} },
        doc! { "op_lease": { "op_fence": -1_i64 } },
    ] {
        assert!(stored_fence(&row).is_err(), "{row}");
    }
    for negative in [-1, i64::MIN] {
        let stored = stored_fence(&doc! { "op_lease": { "op_fence": negative } });
        let change = doc! { "$set": { "status": "closed" } };
        let planned = planned_preemption(&SCHEMA, "record", Some(negative), lease.clone(), change);
        let (Err(stored), Err(planned)) = (stored, planned) else {
            panic!("a takeover was planned over the fence {negative}");
        };
        assert_eq!(planned.to_string(), stored.to_string());
    }
    for (current, mutation, refusal) in [
        (
            Some(i64::MAX),
            doc! { "$set": {} },
            "op_fence exceeds the BSON integer range",
        ),
        (
            Some(4),
            doc! { "$set": { "op_lease": {} } },
            "guarded mutation touches a protected lifecycle field",
        ),
    ] {
        let refused = planned_preemption(&SCHEMA, "record", current, lease.clone(), mutation);
        assert!(matches!(refused, Err(GuardedWriteError::Invalid(detail)) if detail == refusal));
    }
}

#[tokio::test]
async fn guarded_refusals_precede_mongo_access() {
    use cma_kit_mongo::guarded::{check_fence, side_write_on_terminal, GuardedWriteError};

    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .expect("URI parses without opening a connection");
    let collection = client.database("fixture").collection::<Document>("records");
    let mut session = client.start_session().await.unwrap();
    let overflow = i64::MAX as u64 + 1;

    let check = check_fence(&collection, &mut session, "record", overflow).await;
    assert!(matches!(
        check, Err(GuardedWriteError::Invalid(detail)) if detail == "op_fence exceeds the BSON integer range"
    ));

    let invalid_status = side_write_on_terminal(
        &SCHEMA,
        &collection,
        &mut session,
        "record",
        "active",
        overflow,
        &doc! {},
        doc! { "not_an_operator": false },
    )
    .await;
    assert!(matches!(
        invalid_status, Err(GuardedWriteError::Invalid(detail)) if detail == "expected a terminal status"
    ));

    for (lease, expected) in [
        (doc! {}, "invalid stored op_fence"),
        (doc! { "op_fence": -1_i32 }, "op_fence must not be negative"),
        (
            doc! { "op_fence": 0_i64 },
            "revision exceeds the BSON integer range",
        ),
    ] {
        let refusal = side_write_on_terminal(
            &SCHEMA,
            &collection,
            &mut session,
            "record",
            "closed",
            overflow,
            &lease,
            doc! { "not_an_operator": false },
        )
        .await;
        assert!(matches!(
            refusal, Err(GuardedWriteError::Invalid(detail)) if detail == expected
        ));
    }
}

#[test]
fn guarded_metadata_writes_protect_both_nested_generations() {
    use cma_kit_mongo::guarded::{
        side_write_generation_filter, GuardedWriteError, NestedGeneration,
    };

    let [first, second] = SCHEMA.nested_generations;
    let mut touching = vec![
        doc! { "$set": { "record": {} } },
        doc! { "$inc": { SCHEMA.generation: 1 } },
        doc! { "$set": { "status": "ready" } },
        doc! { "$set": { "record.status": "ready" } },
        doc! { "$unset": { "op_lease": "" } },
        doc! { "$unset": { "record.op_lease.op_fence": "" } },
    ];
    for (path, parent) in [(first, "record.first"), (second, "record.second")] {
        touching.extend([
            doc! { "$set": { path: 1 } },
            doc! { "$unset": { parent: "" } },
            doc! { "$set": { format!("{path}.value"): 1 } },
            doc! { "$rename": { path: "record.detail" } },
            doc! { "$rename": { "record.detail": path } },
            doc! { "$rename": { "record.detail": parent } },
        ]);
    }
    for field in [NestedGeneration::First, NestedGeneration::Second] {
        for mutation in &touching {
            assert!(
                matches!(
                    side_write_generation_filter(&SCHEMA, "record-id", field, 4, doc! {}, mutation),
                    Err(GuardedWriteError::Invalid(detail))
                        if detail == "guarded mutation touches a protected lifecycle field"
                ),
                "{field:?}: {mutation}"
            );
        }
        for allowed in [
            doc! { "$set": { "record.first.detail": 1 } },
            doc! { "$set": { "record.second.generation_note": 1 } },
        ] {
            assert!(side_write_generation_filter(
                &SCHEMA,
                "record-id",
                field,
                4,
                doc! {},
                &allowed
            )
            .is_ok());
        }
    }
}

#[tokio::test]
async fn guarded_terminal_writes_accept_only_the_listed_statuses() {
    use cma_kit_mongo::guarded::{side_write_on_terminal, GuardedWriteError};

    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .expect("URI parses without opening a connection");
    let collection = client.database("fixture").collection::<Document>("records");
    let mut session = client.start_session().await.unwrap();
    for (status, expected) in [
        ("closed", "invalid stored op_fence"),
        ("ended", "invalid stored op_fence"),
        ("gone", "invalid stored op_fence"),
        ("ready", "expected a terminal status"),
        ("", "expected a terminal status"),
        ("Closed", "expected a terminal status"),
    ] {
        let refusal = side_write_on_terminal(
            &SCHEMA,
            &collection,
            &mut session,
            "record",
            status,
            1,
            &doc! {},
            doc! {},
        )
        .await;
        assert!(
            matches!(refusal, Err(GuardedWriteError::Invalid(detail)) if detail == expected),
            "{status}"
        );
    }
}
