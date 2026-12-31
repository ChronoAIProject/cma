use cma_core_store::snapshot_agent_projection::{
    rules::{projection_revision_matches, projection_text_matches},
    AgentReader, Projected,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

#[test]
fn agent_projection_checks_all_literal_mirrors() {
    let expected = ["agt", "owner", "sbx", "wks", "wkt", "create"];
    assert!(projection_text_matches(expected, expected.map(Some)));
    for field in 0..expected.len() {
        let mut missing = expected.map(Some);
        missing[field] = None;
        assert!(!projection_text_matches(expected, missing));
    }
    assert!(projection_revision_matches(i64::MAX as u64, Some(i64::MAX)));
    assert!(!projection_revision_matches(u64::MAX, Some(-1)));
    assert!(!projection_revision_matches(0, None));

    let row = doc! {
        "_id": "agt", "owner": "owner", "sandbox_id": "sbx", "workspace_id": "wks", "worktree_id": "wkt",
        "document_schema_version": 1_i64, "revision": 5_i64, "creation_key": "create",
        "record": {
            "id": "agt", "owner": "owner", "sandbox_id": "sbx", "workspace_id": "wks", "worktree_id": "wkt",
            "revision": 5_i64, "creation_key": "create", "created_at": "2026-01-01T00:00:00Z",
        },
    };
    let projected = Projected::read(&row).unwrap();
    assert_eq!(Projected::id(&projected), "agt");
    assert_eq!(projected.owner.as_str(), "owner");
    assert_eq!(projected.revision, 5);
    for field in [
        "_id",
        "owner",
        "sandbox_id",
        "workspace_id",
        "worktree_id",
        "creation_key",
    ] {
        let mut mismatch = row.clone();
        mismatch.insert(field, "different");
        assert_eq!(
            Projected::read(&mismatch),
            Err(SandboxStoreError::Corrupt(
                "Agent lineage projection disagrees with its aggregate".into()
            ))
        );
    }
    let mut wrong_width = row;
    wrong_width.insert("revision", 5_i32);
    assert_eq!(
        Projected::read(&wrong_width),
        Err(SandboxStoreError::Corrupt(
            "Agent lineage projection disagrees with its aggregate".into()
        ))
    );
}
