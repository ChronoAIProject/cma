use cma_core_store::worktrees::{
    read_list_worktree, read_worktree,
    rules::{page_read_limit, permits_create, permits_save},
    worktree_document, worktree_replacement_fields,
};
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use mongodb::bson::{doc, serialize_to_vec, Bson};

#[test]
fn worktree_revision_bounds() {
    assert!(!permits_create(0));
    assert!(permits_create(1));
    assert!(!permits_create(2));
    assert!(permits_save(8, 9));
    assert!(!permits_save(8, 8));
    assert!(!permits_save(8, 10));
    assert!(permits_save(u64::MAX - 1, u64::MAX));
    assert!(!permits_save(u64::MAX, 0));
}

#[test]
fn worktree_page_bounds() {
    assert_eq!(page_read_limit(0, MAX_PAGE_SIZE), None);
    assert_eq!(page_read_limit(1, MAX_PAGE_SIZE), Some(2));
    assert_eq!(page_read_limit(200, MAX_PAGE_SIZE), Some(201));
    assert_eq!(page_read_limit(201, MAX_PAGE_SIZE), None);
}

#[test]
fn worktree_bson_mirrors_preserve_identity_and_types() {
    let row = doc! {
        "_id": "tree", "document_schema_version": 1_i64,
        "workspace_id": "workspace", "sandbox_id": "sandbox", "owner": "owner",
        "name": "wt-1", "status": "ready", "revision": 8_i64,
        "record": {
            "id": "tree", "workspace_id": "workspace", "sandbox_id": "sandbox",
            "owner": "owner", "name": "wt-1", "path": "/home/cma/wt-1",
            "branch": "cma/wt-1", "base_commit": "fixture-commit",
            "status": "ready", "revision": 8_i64,
        },
    };
    let record = read_worktree(&row).unwrap();
    assert_eq!(record.id.as_str(), "tree");
    assert_eq!(record.revision, 8);
    assert_eq!(
        serialize_to_vec(&worktree_document(&record).unwrap()).unwrap(),
        serialize_to_vec(&row).unwrap()
    );
    assert_eq!(
        read_list_worktree(&serialize_to_vec(&row).unwrap()).unwrap(),
        record
    );
    let mut replacement = row.clone();
    replacement.remove("_id");
    assert_eq!(worktree_replacement_fields(&record).unwrap(), replacement);

    for (field, bad) in [
        ("_id", Bson::String("other-tree".into())),
        ("workspace_id", Bson::Null),
        ("sandbox_id", Bson::String("other-sandbox".into())),
        ("owner", Bson::String("other-owner".into())),
        ("name", Bson::String("wt-2".into())),
        ("status", Bson::String("creating".into())),
        ("revision", Bson::Int32(8)),
    ] {
        let mut malformed = row.clone();
        malformed.insert(field, bad);
        assert!(matches!(
            read_worktree(&malformed),
            Err(SandboxStoreError::Corrupt(detail))
                if detail == "worktree query fields disagree with its aggregate"
        ));
        assert!(matches!(
            read_list_worktree(&serialize_to_vec(&malformed).unwrap()),
            Err(SandboxStoreError::Corrupt(detail))
                if detail == "worktree query fields disagree with its aggregate"
        ));
    }
}
