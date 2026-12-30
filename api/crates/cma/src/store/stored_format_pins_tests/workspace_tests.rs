use super::*;
use crate::store::workspaces::{read_workspace, workspace_document};
use layer2_core::sandbox::{Workspace, WorkspaceStatus};

pub(in crate::store) fn legacy_workspace() -> Document {
    doc! {
        "_id": "wks_workspace_format_pin", "document_schema_version": 1_i64,
        "sandbox_id": "sbx_workspace_format_pin", "shard_id": 342_i32, "owner": "owner",
        "name": "claim-format", "origin_type": "manual", "origin_index": null,
        "origin_launch_id": null, "origin_operation_id": null, "status": "preparing",
        "removed_at": null, "work_pending": true, "work_ready_at": NOW,
        "work_lease_expires_at": null, "next_worktree_number": 1_i64, "revision": 1_i64,
        "record": {
            "id": "wks_workspace_format_pin", "sandbox_id": "sbx_workspace_format_pin",
            "owner": "owner", "origin": {"type": "manual"},
            "profile": {
                "id": "wkp_claim_format", "revision": 1_i64, "digest": "fixture-digest",
                "content": {"location": {"type": "directory", "name": "claim-format"},
                    "name": "claim-format", "setup_commands": [], "agent_profiles": []},
            },
            "name": "claim-format", "path": "/home/cma/claim-format",
            "source": {"type": "empty"}, "status": "preparing",
            "work": {"ready_at": NOW, "next_fence": 1_i64, "attempts": 0_i64},
            "next_worktree_number": 1_i64, "created_at": NOW, "revision": 1_i64,
        },
    }
}

fn assert_workspace(row: &Document) -> Workspace {
    let value = read_workspace(&from_bytes(row)).unwrap();
    assert_eq!(value.id.as_str(), "wks_workspace_format_pin");
    assert_eq!(value.status, WorkspaceStatus::Preparing);
    assert_eq!(value.path, "/home/cma/claim-format");
    assert_eq!(value.work.next_fence, 1);
    assert!(value.work.lease.is_none());
    value
}

#[test]
fn legacy_workspace_claim_row_keeps_bson_types_presence_and_key_order() {
    let row = legacy_workspace();
    let workspace = assert_workspace(&row);
    assert_bytes("Workspace", workspace_document(&workspace).unwrap(), &row);

    let mut compatible = row.clone();
    compatible.remove("origin_operation_id");
    compatible.insert("document_schema_version", 1_i32);
    compatible.insert("shard_id", 342_i64);
    let work = compatible
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("work")
        .unwrap();
    work.insert("lease", Bson::Null);
    work.insert("next_fence", 1_i32);
    assert_eq!(assert_workspace(&compatible), workspace);
    assert_bytes(
        "canonical Workspace",
        workspace_document(&workspace).unwrap(),
        &row,
    );

    for (field, invalid) in [
        ("next_fence", Bson::Int64(-1)),
        ("next_fence", Bson::Null),
        ("attempts", Bson::String("0".into())),
    ] {
        let mut malformed = row.clone();
        malformed
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("work")
            .unwrap()
            .insert(field, invalid);
        assert!(matches!(
            read_workspace(&malformed),
            Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(_))
        ));
    }
    let mut unknown = row.clone();
    unknown
        .get_document_mut("record")
        .unwrap()
        .insert("status", "PREPARING");
    assert!(matches!(
        read_workspace(&unknown),
        Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(_))
    ));
}
