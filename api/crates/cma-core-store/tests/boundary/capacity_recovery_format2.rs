use cma_core_store::agent_capacity_recovery::{FORMAT2_INDEXES, FORMAT2_SCHEMA};
use mongodb::{
    bson::{doc, Bson, Document},
    IndexModel,
};

#[test]
fn format2_assets_keep_the_recovery_record_and_ordered_indexes() {
    let schema: Document = serde_json::from_str(FORMAT2_SCHEMA).unwrap();
    let definition = schema.get_document("$jsonSchema").unwrap();
    assert_eq!(definition.get_str("bsonType").unwrap(), "object");
    assert!(!definition.get_bool("additionalProperties").unwrap());
    assert_eq!(
        definition.get_array("required").unwrap(),
        &vec![
            Bson::from("_id"),
            Bson::from("format_version"),
            Bson::from("agent_id"),
            Bson::from("work"),
            Bson::from("result")
        ]
    );
    let properties = definition.get_document("properties").unwrap();
    assert_eq!(
        properties.get_document("format_version").unwrap(),
        &doc! { "bsonType": "long", "enum": [2] }
    );

    let indexes: Vec<IndexModel> = serde_json::from_str(FORMAT2_INDEXES).unwrap();
    let expected = [
        (
            "agent_capacity_recovery_due",
            &["format_version", "work.phase", "work.ready_at", "_id"][..],
        ),
        (
            "agent_capacity_recovery_expired",
            &[
                "format_version",
                "work.phase",
                "work.lease.expires_at",
                "_id",
            ][..],
        ),
        (
            "agent_capacity_recovery_agent",
            &["agent_id", "format_version", "_id"][..],
        ),
    ];
    assert_eq!(indexes.len(), expected.len());
    for (index, (name, fields)) in indexes.iter().zip(expected) {
        let options = index.options.as_ref().unwrap();
        assert_eq!(options.name.as_deref(), Some(name));
        assert_eq!(options.unique, Some(false));
        assert_eq!(options.sparse, Some(false));
        assert_eq!(options.collation.as_ref().unwrap().locale, "simple");
        assert_eq!(
            index.keys.keys().map(String::as_str).collect::<Vec<_>>(),
            fields
        );
        assert!(index.keys.values().all(|value| value.as_i32() == Some(1)));
    }
}
