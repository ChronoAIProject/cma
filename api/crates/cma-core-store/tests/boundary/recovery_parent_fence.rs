use cma_core_store::agent_capacity_recovery::parent_fence::recovery_parent_fence_write;
use mongodb::bson::doc;

#[test]
fn exact_parent_filter_and_write_preserve_bson_types() {
    let (filter, update) = recovery_parent_fence_write("parent", 1, 29, "owner-a");
    assert_eq!(
        filter,
        doc! {
            "_id": "parent",
            "document_schema_version": 1_i64,
            "revision": 29_i64,
            "record.revision": 29_i64,
            "owner": "owner-a",
        }
    );
    assert_eq!(update, doc! {"$inc": {"capacity_recovery_fence": 1_i64}});
    assert_eq!(filter.get_i64("record.revision").unwrap(), 29);
}
