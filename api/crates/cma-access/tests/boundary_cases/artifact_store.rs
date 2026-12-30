use bson::doc;
use cma_access::artifact_store::{
    artifact_metadata_projection, artifact_page_query, artifact_publication_room,
    MAX_AGENT_ARTIFACTS,
};

#[test]
fn artifact_pages_preserve_metadata_and_lookahead() {
    let projection = doc! {
        "_id":1, "agent_id":1, "binding":1, "document_schema_version":1,
        "record.metadata":1, "record.binding":1, "record.authorization":1,
    };
    assert_eq!(artifact_metadata_projection(), projection);

    let binding = doc! {"agent_id":"agent", "binding":{"sandbox_id":"sandbox"}};
    let first = artifact_page_query(binding.clone(), None, 1);
    assert_eq!(first.filter, binding);
    assert_eq!(first.projection, projection);
    assert_eq!(first.sort, doc! {"_id":1});
    assert_eq!(first.limit, 2);

    let cursor = "art_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let next = artifact_page_query(binding, Some(cursor), 50);
    assert_eq!(
        next.filter,
        doc! {"agent_id":"agent", "binding":{"sandbox_id":"sandbox"}, "_id":{"$gt":cursor}},
    );
    assert_eq!(next.projection, projection);
    assert_eq!(next.sort, doc! {"_id":1});
    assert_eq!(next.limit, 51);
}

#[test]
fn artifact_publication_refuses_a_full_registry() {
    assert_eq!(MAX_AGENT_ARTIFACTS, 256);
    assert!(artifact_publication_room(255));
    assert!(!artifact_publication_room(256));
    assert!(!artifact_publication_room(u64::MAX));
}
