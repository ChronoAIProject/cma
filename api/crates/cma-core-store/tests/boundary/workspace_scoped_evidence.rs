use cma_core_store::workspace_worker_store::scoped_evidence::{
    admitted_origin_present, read_admitted_victims,
};
use mongodb::bson::{doc, Bson};

#[test]
fn victim_document_requires_exact_decodable_arrays() {
    let exact = doc! { "agents": ["agent-1", "agent-2"], "worktrees": ["worktree-1"] };
    assert_eq!(
        read_admitted_victims(Some(&exact)),
        Some((vec!["agent-1", "agent-2"], vec!["worktree-1"])),
    );
    assert_eq!(read_admitted_victims(None), None);
    for invalid in [
        doc! { "agents": [], "worktrees": [], "extra": [] },
        doc! { "agents": [], "other": [] },
        doc! { "agents": [Bson::Null], "worktrees": [] },
        doc! { "agents": [], "worktrees": false },
    ] {
        assert_eq!(read_admitted_victims(Some(&invalid)), None);
    }
}

#[test]
fn origin_is_conservative_for_wrong_document_shape_and_null() {
    assert!(admitted_origin_present(&Bson::Null));
    assert!(admitted_origin_present(&Bson::Int32(1)));
    assert!(!admitted_origin_present(&Bson::Document(doc! {})));
    assert!(admitted_origin_present(&Bson::Document(
        doc! { "admitted_fence": null }
    )));
}

#[test]
fn discovery_preserves_cursor_identity_and_protocol() {
    use cma_core_store::workspace_worker_store::scoped_evidence::{after_workspace, scoped_page};
    use cma_operation_runner::writer::Page;
    use cma_sandbox_domain::{
        ownership::PROTOCOL_VERSION,
        placement::{ScopedCursor, WorkScope},
    };

    let filter = doc! { "work_pending": true };
    assert_eq!(
        after_workspace(filter.clone(), "2026-12-30T00:00:00Z", "workspace-a"),
        doc! { "$and": [filter, { "$or": [
            {"work_ready_at": { "$gt": "2026-12-30T00:00:00Z" }},
            {"work_ready_at": "2026-12-30T00:00:00Z", "_id": { "$gt": "workspace-a" }},
        ] }] },
    );
    let mut scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[0],
        placement_revision: 4,
    };
    let cursor = ScopedCursor {
        placement_revision: 4,
        after: ("ready", "workspace-a"),
    };
    assert!(matches!(scoped_page(&scope, Some(&cursor), 1), Page::Read));
    scope.placement_revision = 5;
    scope.protocol = PROTOCOL_VERSION + 1;
    assert!(matches!(
        scoped_page(&scope, Some(&cursor), 1),
        Page::Invalid
    ));
    assert!(matches!(
        scoped_page(&scope, None::<&ScopedCursor<()>>, 1),
        Page::Conflict
    ));
}

#[test]
fn numbered_claim_keeps_exact_parent_and_decline_boundaries() {
    use cma_core_store::workspace_worker_store::scoped_evidence::{
        parent_lock_documents,
        rules::{claim_error, claim_input, claim_path, parent_lock, parent_read, ClaimPath},
    };
    use cma_sandbox_domain::status::WorkspaceStatus;

    let read = parent_read("parent-a", 7, "owner-a");
    assert_eq!(
        parent_lock_documents(parent_lock(read, 13)),
        (
            doc! { "$and": [
                { "_id": "parent-a", "shard_id": 7, "owner": "owner-a",
                    "ledger_maintenance": { "$exists": false } },
                { "revision": 13_i64, "$expr": { "$eq": ["$shard_id", 7] } },
            ] },
            doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
        ),
    );
    assert_eq!(claim_error(true, "driver"), Ok(()));
    assert_eq!(claim_error(false, "driver"), Err("driver"));
    assert!(matches!(
        claim_path(WorkspaceStatus::Preparing),
        ClaimPath::Creation
    ));
    assert!(matches!(
        claim_path(WorkspaceStatus::Removing),
        ClaimPath::Removal
    ));
    assert!(matches!(
        claim_path(WorkspaceStatus::Ready),
        ClaimPath::Removal
    ));
    assert_eq!(claim_input(None::<u64>), Err(()));
    assert_eq!(claim_input(Some(7u64)), Ok(7));
}

#[test]
fn creation_route_refuses_mismatched_observation() {
    use cma_core_store::workspace_worker_store::scoped_evidence::lease_choice::{
        creation_id, creation_read, creation_result, removal_result, CreationRead,
    };
    use cma_operation_runner::{claim::Probe, writer::LeasePlan};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

    let id = creation_id("workspace-a");
    assert_eq!(
        (id.prefix, id.workspace, id.suffix),
        ("workspace:", "workspace-a", ":create")
    );
    assert!(matches!(
        creation_read(Probe::Start, None::<u8>),
        CreationRead::Start
    ));
    assert!(matches!(
        creation_read(Probe::Start, Some(1)),
        CreationRead::Decline
    ));
    assert!(matches!(
        creation_read(Probe::Decode, None::<u8>),
        CreationRead::Decline
    ));
    assert!(matches!(
        creation_read(Probe::Decode, Some(7)),
        CreationRead::Decode(7)
    ));
    assert!(matches!(
        creation_read(Probe::Decline, Some(7)),
        CreationRead::Decline
    ));

    let incumbent = ActiveOpLease::successor(
        None,
        "workspace:workspace-a:remove:7".into(),
        MajorOpKind::RemoveWorkspace,
        "worker-a".into(),
        0,
    )
    .unwrap();
    assert_eq!(creation_result(LeasePlan::Resume, None), Err(()));
    assert_eq!(
        creation_result(LeasePlan::Resume, Some(incumbent.clone())),
        Ok(Some(incumbent.clone()))
    );
    assert_eq!(
        creation_result(LeasePlan::Restart(incumbent.clone()), None),
        Err(())
    );
    assert_eq!(
        removal_result(LeasePlan::Restart(incumbent.clone())),
        Ok(Some(incumbent))
    );
    assert_eq!(removal_result(LeasePlan::Resume), Err(()));
}
