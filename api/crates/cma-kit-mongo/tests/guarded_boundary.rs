use bson::{doc, Bson, Document};
use cma_kit_mongo::{read_record, record_bson, require_version, signed, unsigned};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Deserialize, Serialize)]
struct Record {
    field: String,
    count: i64,
}

#[test]
fn record_envelope_keeps_version_and_error_precedence() {
    let record = Record {
        field: " Mixed ".into(),
        count: 7,
    };
    assert_eq!(
        record_bson(&record).unwrap(),
        Bson::Document(doc! {"field":" Mixed ", "count":7_i64})
    );
    for version in [Bson::Int32(3), Bson::Int64(3)] {
        let row = doc! {"document_schema_version":version, "record":{"field":" Mixed ", "count":7_i64}, "extra":true};
        assert_eq!(require_version(&row, 3), Ok(()));
        assert_eq!(read_record::<Record>(&row, 3).unwrap(), record);
    }
    for row in [
        doc! {},
        doc! {"record":{"field":"no version","count":7_i64}},
    ] {
        assert_eq!(
            require_version(&row, 3),
            Err("stored document has no schema version".into())
        );
        assert_eq!(
            read_record::<Record>(&row, 3),
            Err("stored document has no schema version".into())
        );
    }
    for value in [
        Bson::Int32(2),
        Bson::Int64(4),
        Bson::Double(3.0),
        Bson::String("3".into()),
        Bson::Null,
    ] {
        let row = doc! {"document_schema_version":value.clone(), "record":false};
        let refusal = format!("unsupported document schema version {value}");
        assert_eq!(require_version(&row, 3), Err(refusal.clone()));
        assert_eq!(read_record::<Record>(&row, 3), Err(refusal));
    }
    let row = doc! {"document_schema_version":3_i64};
    assert_eq!(
        read_record::<Record>(&row, 3),
        Err("stored document has no aggregate record".into())
    );
    let malformed = Bson::Document(doc! {"count":7_i64});
    let row = doc! {"document_schema_version":3_i32, "record":malformed.clone()};
    assert_eq!(
        read_record::<Record>(&row, 3),
        Err(bson::deserialize_from_bson::<Record>(malformed)
            .unwrap_err()
            .to_string())
    );
    assert_eq!(
        signed(i64::MAX as u64 + 1, "fence"),
        Err("fence exceeds the BSON integer range".into())
    );
    assert_eq!(
        unsigned(-1, "revision"),
        Err("revision must not be negative".into())
    );
}

#[test]
fn topology_reexport_preserves_original_path_and_types() {
    use cma_kit_mongo::topology::{
        require_transaction_topology_with_standalone_message, validate_transaction_server,
        TopologyError,
    };
    use std::future::Future;

    let query = mongodb::error::Error::custom("fixture topology query error");
    let expected_query = query.to_string();
    match TopologyError::Query(query) {
        TopologyError::Query(error) => assert_eq!(error.to_string(), expected_query),
        TopologyError::Unsupported(_) => panic!("expected query error variant"),
    }
    let refusal = validate_transaction_server(&doc! {"maxWireVersion": 25_i32}).unwrap_err();
    assert_eq!(refusal, "transactions require a replica set or mongos");
    match TopologyError::Unsupported(refusal) {
        TopologyError::Unsupported(detail) => {
            assert_eq!(detail, "transactions require a replica set or mongos");
        }
        TopologyError::Query(_) => panic!("expected unsupported error variant"),
    }

    let _ = |database: &mongodb::Database| {
        fn assert_future<F: Future<Output = Result<(), TopologyError>> + Send>(_: F) {}
        assert_future(require_transaction_topology_with_standalone_message(
            database,
            "sandbox-model transactions require a replica set or mongos",
        ));
    };
}

#[tokio::test]
async fn transaction_reexports_keep_function_items_and_typed_callers() {
    use cma_kit_mongo::transactions::{
        commit_with, is_confirmed_body_retry, is_duplicate_key, is_transient, CommitFailure,
        CommitOperation, CommitResolution,
    };

    struct Commit(CommitFailure<&'static str>);

    impl CommitOperation for Commit {
        type Error = &'static str;

        async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
            Err(match self.0 {
                CommitFailure::Unknown(detail) => CommitFailure::Unknown(detail),
                CommitFailure::Transient(detail) => CommitFailure::Transient(detail),
                CommitFailure::Failed(detail) => CommitFailure::Failed(detail),
            })
        }
    }

    let error = mongodb::error::Error::custom("plain driver error");
    assert!(!is_confirmed_body_retry(&error));
    assert!(!is_duplicate_key(&error));
    assert!(!is_transient(&error));

    assert!(matches!(
        commit_with(&mut Commit(CommitFailure::Unknown("uncertain"))).await,
        CommitResolution::Unknown("uncertain")
    ));
    assert!(matches!(
        commit_with(&mut Commit(CommitFailure::Transient("confirmed abort"))).await,
        CommitResolution::Retry("confirmed abort")
    ));
}

#[tokio::test]
async fn collection_and_bson_reexports_keep_original_items() {
    use cma_kit_mongo::majority_collection;
    use mongodb::options::{Acknowledgment, ReadConcernLevel};

    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .expect("URI parses without opening a connection");
    let collection = majority_collection::<Record>(&client.database("fixture"), "records");
    assert_eq!(collection.name(), "records");
    assert_eq!(
        collection.read_concern().map(|concern| &concern.level),
        Some(&ReadConcernLevel::Majority)
    );
    assert_eq!(
        collection
            .write_concern()
            .and_then(|concern| concern.w.as_ref()),
        Some(&Acknowledgment::Majority)
    );
    assert_eq!(record_bson(&7_i64), Ok(Bson::Int64(7)));
    assert_eq!(signed(7, "fence"), Ok(7));
    assert_eq!(unsigned(7, "revision"), Ok(7));
}

#[test]
fn guarded_filters_preserve_exact_predicates() {
    use cma_kit_mongo::guarded::{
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
    use cma_kit_mongo::guarded::{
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
