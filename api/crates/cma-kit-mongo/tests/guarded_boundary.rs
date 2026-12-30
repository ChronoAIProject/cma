use bson::{doc, Bson};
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
