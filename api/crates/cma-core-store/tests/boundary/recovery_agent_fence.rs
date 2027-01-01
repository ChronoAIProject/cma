use cma_core_store::agent_capacity_recovery::agent_fence::recovery_agent_fence_filter;
use mongodb::bson::{doc, Bson};

#[test]
fn agent_fence_keeps_signed_coordinates_and_exact_envelope() {
    let row = doc! {
        "document_schema_version": 2_i64,
        "agent_log_format": 2_i32,
        "agent_log_incarnation": Bson::Null,
        "unrelated": "omitted",
    };
    let filter = recovery_agent_fence_filter("agent", "owner-a", "sandbox", 19, 23, &row);
    let expected = doc! {
        "_id": "agent",
        "owner": "owner-a",
        "sandbox_id": "sandbox",
        "revision": 19_i64,
        "last_seq": 23_i64,
        "document_schema_version": 2_i64,
        "agent_log_format": 2_i32,
        "agent_log_incarnation": Bson::Null,
        "agent_log_head_revision": {"$exists": false},
    };
    assert_eq!(filter, expected);
    assert_eq!(
        filter.iter().map(|(key, _)| key).collect::<Vec<_>>(),
        expected.iter().map(|(key, _)| key).collect::<Vec<_>>()
    );
}
