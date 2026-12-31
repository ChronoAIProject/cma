use cma_core_store::agent_commands::queued_resource_fences::rules::{
    fence_plan, matched_resource, Resource, RowKind, SchemaVersion,
};
use mongodb::bson::doc;

#[test]
fn edit_belongs_only_to_the_agent_and_parent_keeps_its_version() {
    let agent = Resource {
        id: "agent-one",
        revision: 17,
        created_at: "2026-01-01T00:00:00Z",
    };
    let parent = Resource {
        id: "sandbox-one",
        revision: 19,
        created_at: "2025-12-31T23:59:00Z",
    };
    let edit = doc! {"$set": {"record.revision": 18_i64}};
    let [first, second] = fence_plan(agent, parent, Some(edit.clone()), 1);
    assert_eq!(first.row, RowKind::Agent);
    assert_eq!(first.resource.id, "agent-one");
    assert_eq!(first.resource.revision, 17);
    assert_eq!(first.resource.created_at, "2026-01-01T00:00:00Z");
    assert_eq!(first.schema, SchemaVersion::Either([1, 2]));
    assert_eq!(first.prepared_update, Some(edit));
    assert_eq!(second.row, RowKind::Sandbox);
    assert_eq!(second.resource.id, "sandbox-one");
    assert_eq!(second.resource.revision, 19);
    assert_eq!(second.resource.created_at, "2025-12-31T23:59:00Z");
    assert_eq!(second.schema, SchemaVersion::Exact(1));
    assert_eq!(second.prepared_update, None);

    let [first, second] = fence_plan::<()>(first.resource, second.resource, None, 2);
    assert_eq!(first.prepared_update, None);
    assert_eq!(second.prepared_update, None);
    assert_eq!(second.schema, SchemaVersion::Exact(2));
}

#[test]
fn only_one_guarded_match_can_advance() {
    assert!(!matched_resource(0));
    assert!(matched_resource(1));
    assert!(!matched_resource(2));
    assert!(!matched_resource(u64::MAX));
}
