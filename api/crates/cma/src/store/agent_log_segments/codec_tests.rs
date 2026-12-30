use super::{read_format, FORMAT};
use mongodb::bson::{self, doc};

#[test]
fn envelope_is_an_old_reader_tripwire_without_changing_other_collections() {
    let mut document = doc! {"document_schema_version":1_i64};
    assert_eq!(read_format(&document).unwrap(), None);
    document.insert("agent_log_format", FORMAT);
    assert!(read_format(&document).is_err());
    document.insert("document_schema_version", 2_i64);
    document.insert("agent_log_incarnation", "0".repeat(64));
    document.insert("agent_log_head_revision", 1_i64);
    assert!(read_format(&document).unwrap().is_some());
    assert!(crate::store::sandbox_mongo::require_version(&document).is_err());
    for version in [
        bson::Bson::Int64(3),
        bson::Bson::String("2".into()),
        bson::Bson::Array(vec![2_i64.into()]),
    ] {
        document.insert("document_schema_version", version);
        assert!(read_format(&document).is_err());
    }
}
