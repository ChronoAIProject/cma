use bson::{doc, Bson};
use cma_am_mongo_primitives::{read_record, record_bson, require_version, signed, unsigned};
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
    use cma_am_mongo_primitives::topology as original;
    use cma_kit_mongo::topology as target;
    use std::future::Future;

    fn forward_error(error: original::TopologyError) -> target::TopologyError {
        error
    }
    fn reverse_error(error: target::TopologyError) -> original::TopologyError {
        error
    }

    let query = mongodb::error::Error::custom("fixture topology query error");
    let expected_query = query.to_string();
    match forward_error(original::TopologyError::Query(query)) {
        target::TopologyError::Query(error) => assert_eq!(error.to_string(), expected_query),
        target::TopologyError::Unsupported(_) => panic!("expected query error variant"),
    }
    match reverse_error(target::TopologyError::Unsupported(
        "sandbox-model transactions require a replica set or mongos".into(),
    )) {
        original::TopologyError::Unsupported(detail) => {
            assert_eq!(
                detail,
                "sandbox-model transactions require a replica set or mongos"
            );
        }
        original::TopologyError::Query(_) => panic!("expected unsupported error variant"),
    }

    let _ = |database: &mongodb::Database| {
        fn assert_future<F: Future<Output = Result<(), original::TopologyError>>>(_: F) {}
        assert_future(original::require_transaction_topology(database));
    };
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_STANDALONE_URI pointing at standalone MongoDB"]
async fn topology_queries_the_database_and_keeps_the_legacy_refusal() {
    use cma_am_mongo_primitives::topology::{require_transaction_topology, TopologyError};

    let uri = std::env::var("CHRONO_TEST_MONGODB_STANDALONE_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database("guarded_topology_fixture");
    let response = database.run_command(doc! { "hello": 1_i32 }).await.unwrap();
    assert!(!response.contains_key("setName"));
    assert_ne!(response.get_str("msg").ok(), Some("isdbgrid"));
    assert!(matches!(
        require_transaction_topology(&database).await,
        Err(TopologyError::Unsupported(detail))
            if detail == "sandbox-model transactions require a replica set or mongos"
    ));
}

#[tokio::test]
async fn transaction_reexports_keep_function_items_and_typed_callers() {
    use cma_am_mongo_primitives::transactions as original;
    use cma_kit_mongo::transactions as target;

    struct Commit;

    impl original::CommitOperation for Commit {
        type Error = &'static str;

        async fn commit(&mut self) -> Result<(), original::CommitFailure<Self::Error>> {
            Err(original::CommitFailure::Transient("confirmed abort"))
        }
    }

    fn same<T>(_: T, _: T) {}
    same(
        original::commit_with::<Commit>,
        target::commit_with::<Commit>,
    );
    same(
        original::is_confirmed_body_retry,
        target::is_confirmed_body_retry,
    );
    same(original::is_duplicate_key, target::is_duplicate_key);
    same(original::is_transient, target::is_transient);

    fn forward_failure<E>(failure: original::CommitFailure<E>) -> target::CommitFailure<E> {
        failure
    }
    fn reverse_resolution<E>(
        resolution: target::CommitResolution<E>,
    ) -> original::CommitResolution<E> {
        resolution
    }

    match forward_failure(original::CommitFailure::Unknown("uncertain")) {
        target::CommitFailure::Unknown(detail) => assert_eq!(detail, "uncertain"),
        target::CommitFailure::Transient(_) => panic!("expected unknown failure variant"),
        target::CommitFailure::Failed(_) => panic!("expected unknown failure variant"),
    }

    match reverse_resolution(target::commit_with(&mut Commit).await) {
        original::CommitResolution::Retry(detail) => assert_eq!(detail, "confirmed abort"),
        original::CommitResolution::Committed => panic!("expected retry resolution"),
        original::CommitResolution::Unknown(_) => panic!("expected retry resolution"),
        original::CommitResolution::Failed(_) => panic!("expected retry resolution"),
    }
}

#[test]
fn collection_and_bson_reexports_keep_original_items() {
    fn same<T>(_: T, _: T) {}

    same(
        cma_am_mongo_primitives::majority_collection::<Record>,
        cma_kit_mongo::majority_collection::<Record>,
    );
    same(record_bson::<Record>, cma_kit_mongo::record_bson::<Record>);
    same(signed, cma_kit_mongo::signed);
    same(unsigned, cma_kit_mongo::unsigned);
}

#[path = "boundary/guarded_boundary.rs"]
mod guarded_boundary;
