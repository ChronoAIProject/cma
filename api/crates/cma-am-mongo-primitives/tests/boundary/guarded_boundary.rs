use bson::{doc, Document};

#[test]
fn guarded_errors_keep_the_display_and_original_source() {
    use cma_am_mongo_primitives::guarded::GuardedWriteError;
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
    use cma_am_mongo_primitives::guarded::{
        lifecycle_admission_filter, side_write_generation_filter, RuntimeGenerationField,
    };

    assert_eq!(
        lifecycle_admission_filter("sandbox", None, "queued", doc! {}).unwrap(),
        doc! {
            "_id": "sandbox",
            "$and": [
                { "status": "queued" },
                { "status": { "$nin": ["retired", "deleted", "removed"] } },
            ],
            "$expr": { "$and": [
                { "$eq": [{ "$type": "$status" }, "string"] },
                { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] },
            ] },
        }
    );
    assert_eq!(
        lifecycle_admission_filter(
            "sandbox",
            Some(0),
            "queued",
            doc! { "owner": "fixture", "revision": 7_i64 },
        )
        .unwrap(),
        doc! {
            "_id": "sandbox",
            "$and": [
                { "status": "queued" },
                { "status": { "$nin": ["retired", "deleted", "removed"] } },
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
            RuntimeGenerationField::AgentConversation,
            "record.conversation.runtime_generation",
            "$record.conversation.runtime_generation",
        ),
        (
            RuntimeGenerationField::SandboxProvision,
            "record.runtime.provision_generation",
            "$record.runtime.provision_generation",
        ),
    ] {
        assert_eq!(
            side_write_generation_filter(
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
                    { "status": { "$nin": ["retired", "deleted", "removed"] } },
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
fn guarded_refusals_preserve_error_order() {
    use cma_am_mongo_primitives::guarded::{
        side_write_generation_filter, GuardedWriteError, RuntimeGenerationField,
    };
    use std::error::Error;

    let filter = |generation, mutation: Document| {
        side_write_generation_filter(
            "record-id",
            RuntimeGenerationField::AgentConversation,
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
        "record.conversation.runtime_generation exceeds the BSON integer range",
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
        doc! { "$rename": { "record.detail": "record.runtime.provision_generation" } },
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

#[tokio::test]
async fn guarded_refusals_precede_mongo_access() {
    use cma_am_mongo_primitives::guarded::{check_fence, side_write_on_terminal, GuardedWriteError};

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
            &collection,
            &mut session,
            "record",
            "retired",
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
