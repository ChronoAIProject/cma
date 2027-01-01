use cma_pools::runtime_activity_projection as projection;
use mongodb::bson::{doc, Bson};

#[test]
fn activity_projection_uses_ordered_bson_inclusions() {
    assert_eq!(
        projection::order(),
        doc! {
            "_id": 1,
            "document_schema_version": 1,
            "last_order": 1,
            "next_fence": 1,
            "lease": 1,
        }
    );
    let tail = projection::log_tail();
    assert_eq!(
        tail.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "_id",
            "document_schema_version",
            "agent_id",
            "seq",
            "record.agent_id",
            "record.seq",
            "record.appended_at",
            "record.kind.type",
        ]
    );
    assert!(!tail.contains_key("record.kind"));
    for capture in [
        projection::sandbox(),
        projection::workspace(),
        projection::agent(),
        projection::command(),
        projection::head(),
        tail,
    ] {
        assert!(capture.values().all(|value| value == &Bson::Int32(1)));
        assert_eq!(capture.get_i32("_id").unwrap(), 1);
    }
}
