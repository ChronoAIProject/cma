use cma_core_store::workspace_operation_custody::{rules::*, *};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus};
use mongodb::bson::{doc, serialize_to_bson, Bson};

const NOW_MS: i64 = 1_794_000_000_000;

#[test]
fn custody_rules_bind_the_lease_and_the_paused_sandbox() {
    let lease = NumberedLease {
        operation: "workspace:wks_a:create",
        kind: MajorOpKind::CreateWorkspace,
        owner: "member",
        fence: 4,
        origin: 2,
    };
    let creates = MajorOpKind::CreateWorkspace;
    assert!(stored_lease_is_valid(lease, creates));
    assert!(!stored_lease_is_valid(lease, MajorOpKind::RemoveWorkspace));
    for broken in [
        NumberedLease {
            operation: "",
            ..lease
        },
        NumberedLease { owner: "", ..lease },
        NumberedLease { origin: 0, ..lease },
        NumberedLease { fence: 0, ..lease },
        NumberedLease { origin: 5, ..lease },
    ] {
        assert!(!stored_lease_is_valid(broken, creates), "{broken:?}");
    }

    assert!(lease_is_the_acquired_one(lease, lease));
    for replaced in [
        NumberedLease {
            operation: "workspace:wks_b:create",
            ..lease
        },
        NumberedLease {
            kind: MajorOpKind::RemoveWorkspace,
            ..lease
        },
        NumberedLease {
            owner: "other",
            ..lease
        },
        NumberedLease { fence: 5, ..lease },
        NumberedLease { origin: 3, ..lease },
    ] {
        assert!(!lease_is_the_acquired_one(replaced, lease), "{replaced:?}");
    }

    for (lease, unclaimed, claimable) in [
        (Some(()), false, true),
        (Some(()), true, true),
        (None, true, true),
        (None, false, false),
    ] {
        assert_eq!(operation_can_be_claimed(lease, unclaimed), claimable);
    }

    let removes = MajorOpKind::RemoveWorkspace;
    assert!(removal_can_settle(WorkspaceStatus::Removing, removes));
    assert!(!removal_can_settle(WorkspaceStatus::Removing, creates));
    assert!(!removal_can_settle(WorkspaceStatus::Failed, removes));

    let removal = OfflineRemoval {
        parent: "sbx_a",
        parent_owner: "owner",
        parent_status: SandboxStatus::Paused,
        parent_runtime: None,
        sandbox: "sbx_a",
        owner: "owner",
        status: WorkspaceStatus::Removing,
        kind: removes,
    };
    assert!(offline_removal_can_settle(removal));
    for other in [
        OfflineRemoval {
            parent_status: SandboxStatus::Active,
            ..removal
        },
        OfflineRemoval {
            parent_runtime: Some("runtime"),
            ..removal
        },
        OfflineRemoval {
            sandbox: "sbx_b",
            ..removal
        },
        OfflineRemoval {
            owner: "other",
            ..removal
        },
        OfflineRemoval {
            status: WorkspaceStatus::Failed,
            ..removal
        },
        OfflineRemoval {
            kind: creates,
            ..removal
        },
    ] {
        assert!(!offline_removal_can_settle(other), "{other:?}");
    }

    let path = "/home/cma/project";
    assert!(directory_is_admitted(true, path, path));
    assert!(!directory_is_admitted(false, path, path));
    assert!(!directory_is_admitted(true, "/home/cma/other", path));
}

#[test]
fn a_stored_operation_lease_is_read_only_in_its_exact_shape() {
    let creates = MajorOpKind::CreateWorkspace;
    let lease = ActiveOpLease::successor(None, "create".into(), creates, "member".into(), NOW_MS);
    let lease = lease.unwrap();
    let stored = serialize_to_bson(&lease).unwrap();
    assert_eq!(lease_bson(&lease), Ok(stored.clone()));
    assert_eq!(workspace_operation_lease(None, creates), Ok(None));
    assert_eq!(
        workspace_operation_lease(Some(&stored), creates),
        Ok(stored.as_document())
    );
    let changed = |name: &str, value: Bson| {
        let mut row = stored.as_document().unwrap().clone();
        row.insert(name, value);
        Bson::Document(row)
    };
    let corrupt = Err(SandboxStoreError::Corrupt(
        "invalid Workspace operation lease".into(),
    ));
    for row in [
        Bson::Null,
        Bson::String("lease".into()),
        Bson::Document(doc! {}),
        changed("op_id", "".into()),
        changed("owner_member", "".into()),
        changed("op_kind", 1_i32.into()),
        changed("phase", Bson::Null),
        changed("admitted_fence", 9_i64.into()),
        changed("unknown", 1_i64.into()),
    ] {
        assert_eq!(
            workspace_operation_lease(Some(&row), creates),
            corrupt,
            "{row}"
        );
    }
    assert_eq!(
        workspace_operation_lease(Some(&stored), MajorOpKind::RemoveWorkspace),
        corrupt
    );
}

#[test]
fn the_first_lease_of_a_workspace_is_open_at_its_admission() {
    let workspace = super::workspace_removal_children::workspace();
    let at = "2026-11-07T21:20:00Z";
    let admitted = mongodb::bson::DateTime::parse_rfc3339_str(at)
        .unwrap()
        .timestamp_millis();
    let lease = initial_workspace_lease(&workspace, at).ok().unwrap();
    assert_eq!(initial_lease_end(admitted), admitted);
    assert_eq!(lease.lease_until_ms, admitted);
    assert_eq!(lease.op_id, "workspace:wks_fixture:create");
    assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
    assert_eq!((lease.op_fence, lease.originating_fence()), (1, 1));
    assert_eq!(lease.owner_member, "workspace-admission");
    let usual = ActiveOpLease::successor(
        None,
        lease.op_id.clone(),
        lease.op_kind,
        lease.owner_member.clone(),
        admitted,
    )
    .unwrap();
    assert!(usual.lease_until_ms > admitted);
    assert_eq!(lease.deadline_at_ms, usual.deadline_at_ms);
    assert!(initial_workspace_lease(&workspace, "yesterday").is_err());
}

#[test]
fn only_an_applied_removal_write_succeeds() {
    use cma_core_store::guarded::TransitionOutcome;
    assert_eq!(
        removal_write_answer(Ok::<_, &str>(TransitionOutcome::Applied)),
        RemovalWrite::Applied
    );
    for outcome in [TransitionOutcome::Superseded, TransitionOutcome::StaleFence] {
        assert_eq!(
            removal_write_answer(Ok::<_, &str>(outcome)),
            RemovalWrite::Conflict
        );
    }
    assert_eq!(
        removal_write_answer(Err("the storage error")),
        RemovalWrite::Failed("the storage error")
    );
}
