use cma_core_store::worktrees::{
    read_list_worktree, read_worktree,
    rules::{
        cas_matched_one, classify_unmatched_write, finish_page, page_read_limit, permits_create,
        permits_save, WorktreeMiss,
    },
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
fn worktree_continuation_uses_the_last_delivered_row() {
    let (delivered, index) = finish_page(vec!["tree-1", "tree-2", "tree-3"], 2);
    assert_eq!(delivered, ["tree-1", "tree-2"]);
    assert_eq!(index.map(|index| delivered[index]), Some("tree-2"));
    assert_eq!(
        finish_page(vec!["tree-1", "tree-2"], 2),
        (vec!["tree-1", "tree-2"], None)
    );
    assert_eq!(finish_page(Vec::<&str>::new(), 2), (Vec::new(), None));
}

#[test]
fn worktree_cas_preserves_exact_acknowledgment_and_miss() {
    assert!(!cas_matched_one(0));
    assert!(cas_matched_one(1));
    assert!(!cas_matched_one(2));
    assert_eq!(
        classify_unmatched_write::<&str>(None),
        Ok(WorktreeMiss::Missing)
    );
    assert_eq!(
        classify_unmatched_write::<&str>(Some(Ok(()))),
        Ok(WorktreeMiss::Conflict)
    );
    assert_eq!(
        classify_unmatched_write(Some(Err("schema 2"))),
        Err("schema 2")
    );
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
    let mut oversized = record.clone();
    oversized.revision = i64::MAX as u64 + 1;
    for refused in [
        worktree_document(&oversized),
        worktree_replacement_fields(&oversized),
    ] {
        assert!(matches!(
            refused,
            Err(SandboxStoreError::Corrupt(detail))
                if detail == "worktree revision exceeds the BSON integer range"
        ));
    }

    for (field, bad) in [
        ("_id", Bson::String("other-tree".into())),
        ("workspace_id", Bson::Null),
        ("sandbox_id", Bson::String("other-sandbox".into())),
        ("owner", Bson::String("other-owner".into())),
        ("name", Bson::String("wt-2".into())),
        ("status", Bson::String("creating".into())),
        ("status", Bson::Boolean(true)),
        ("revision", Bson::Int32(8)),
        ("revision", Bson::Int64(9)),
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

    for status in ["creating", "ready", "failed", "removing", "removed"] {
        let mut retained = row.clone();
        retained.insert("status", status);
        retained
            .get_document_mut("record")
            .unwrap()
            .insert("status", status);
        let aggregate = read_worktree(&retained).unwrap();
        assert_eq!(
            serialize_to_vec(&worktree_document(&aggregate).unwrap()).unwrap(),
            serialize_to_vec(&retained).unwrap()
        );
        assert_eq!(
            read_list_worktree(&serialize_to_vec(&retained).unwrap()).unwrap(),
            aggregate
        );
    }
}

#[test]
fn either_mirror_mismatch_refuses_the_aggregate() {
    use cma_core_store::worktrees::rules::{record_mirrors_match, WorktreeMirrors, WorktreeState};

    let value = WorktreeMirrors {
        id: "tree",
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        name: "wt-1",
    };
    let stored = WorktreeMirrors {
        id: Some("tree"),
        workspace: Some("workspace"),
        sandbox: Some("sandbox"),
        owner: Some("owner"),
        name: Some("wt-1"),
    };
    let state = WorktreeState {
        status: "ready",
        revision: 4,
    };
    let stored_state = WorktreeState {
        status: Some("ready"),
        revision: Some(4),
    };
    assert!(record_mirrors_match(stored, value, stored_state, state));
    for foreign in [
        WorktreeMirrors {
            owner: Some("other"),
            ..stored
        },
        WorktreeMirrors {
            name: None,
            ..stored
        },
    ] {
        assert!(!record_mirrors_match(foreign, value, stored_state, state));
    }
    for changed in [
        WorktreeState {
            status: Some("deleted"),
            ..stored_state
        },
        WorktreeState {
            revision: Some(5),
            ..stored_state
        },
        WorktreeState {
            revision: None,
            ..stored_state
        },
    ] {
        assert!(!record_mirrors_match(stored, value, changed, state));
    }
}

#[test]
fn worktree_lookup_names_only_the_requested_identity() {
    let lookup = cma_core_store::worktrees::rules::worktree_lookup("wt_1");
    assert_eq!((lookup.field, lookup.id), ("_id", "wt_1"));
}
