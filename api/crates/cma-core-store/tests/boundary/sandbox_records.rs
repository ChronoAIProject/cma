use cma_core_store::sandbox_storage::record_rules::{
    stored_field, stored_number_matches, stored_text_matches, topology_prefix, StoredField,
};
use cma_core_store::sandbox_storage::{
    i64_field_matches, nullable, read_record, require_transaction_topology, require_version,
    string_field_matches,
};
use cma_core_store::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use layer2_core::StoreError;
use mongodb::bson::{doc, Bson};
use mongodb::options::ClientOptions;
use mongodb::{Client, Database};
use std::time::Duration;

/// A database whose server never answers.
pub(super) async fn silent_database() -> Database {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    Client::with_options(options).unwrap().database("cma")
}

pub(super) async fn silent_store() -> CoreStore {
    CoreStore::new(silent_database().await)
}

#[test]
fn a_record_is_read_only_at_the_current_version() {
    let current = doc! { "document_schema_version": DOCUMENT_SCHEMA_VERSION, "record": "kept" };
    assert_eq!(read_record::<String>(&current), Ok("kept".to_owned()));
    assert_eq!(require_version(&current), Ok(()));
    let next = doc! { "document_schema_version": DOCUMENT_SCHEMA_VERSION + 1, "record": "kept" };
    let refused = Err("unsupported document schema version 2".to_owned());
    assert_eq!(read_record::<String>(&next), refused.clone());
    assert_eq!(require_version(&next), refused.map(|_: String| ()));
    assert_eq!(
        require_version(&doc! { "record": "kept" }),
        Err("stored document has no schema version".to_owned())
    );
}

#[test]
fn only_an_equal_field_of_its_type_matches() {
    let row = doc! { "text": "a1", "number": 7_i64, "narrow": 7_i32, "null": Bson::Null };
    assert!(string_field_matches(&row, "text", "a1"));
    assert!(!string_field_matches(&row, "text", "a2"));
    assert!(i64_field_matches(&row, "number", 7));
    assert!(!i64_field_matches(&row, "number", 8));
    for field in ["narrow", "text", "null", "missing"] {
        assert!(!i64_field_matches(&row, field, 7), "{field}");
    }
    for field in ["number", "null", "missing"] {
        assert!(!string_field_matches(&row, field, "a1"), "{field}");
    }
    assert!(!stored_text_matches(None, ""));
    assert!(!stored_number_matches(None, 0));
}

#[test]
fn an_absent_text_is_an_explicit_null() {
    let text = "name".to_owned();
    assert_eq!(nullable(Some(&text)), Bson::String(text.clone()));
    assert_eq!(nullable(Some(&String::new())), Bson::String(String::new()));
    assert_eq!(nullable(None), Bson::Null);
    assert_eq!(stored_field(Some(1)), StoredField::Value(1));
    assert_eq!(stored_field(None::<u8>), StoredField::Null);
}

#[tokio::test]
async fn an_unasked_server_is_described() {
    let Err(StoreError::Unavailable(detail)) =
        require_transaction_topology(&silent_database().await).await
    else {
        panic!("an unreachable server has no topology");
    };
    assert!(
        detail.starts_with("inspect Mongo transaction topology: "),
        "{detail}"
    );
    assert_eq!(topology_prefix(true), "");
    assert_eq!(
        topology_prefix(false),
        "inspect Mongo transaction topology: "
    );
}
