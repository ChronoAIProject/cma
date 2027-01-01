use cma_core_store::workspace_worker_store::scoped_evidence::{
    admitted_origin_present, read_admitted_victims,
};
use mongodb::bson::{doc, Bson};

#[test]
fn removal_restart_uses_the_incumbent_write_fence() {
    use cma_core_store::workspace_worker_store::scoped_evidence::lease_choice::{
        plan_scoped_removal, removal_suffix, scoped_removal_identity,
    };
    use cma_operation_runner::writer::{ClaimRequest, LeasePlan, ObservedCustody};
    use cma_sandbox_domain::{
        lease::{ActiveOpLease, MajorOpKind, RemovalIdentity},
        status::WorkspaceStatus,
    };

    assert_eq!(
        removal_suffix(b"workspace:wks_local", b"workspace:"),
        Some(&b"wks_local"[..])
    );
    assert_eq!(removal_suffix(b"workspace:wks_local", b"sandbox:"), None);
    assert!(matches!(
        scoped_removal_identity("wks_local", "workspace:wks_local:remove:1"),
        Some(RemovalIdentity::Revision(1))
    ));
    assert!(matches!(
        scoped_removal_identity(
            "wks_local",
            "workspace:wks_local:remove-after:18446744073709551615"
        ),
        Some(RemovalIdentity::PredecessorFence(u64::MAX))
    ));
    for raw in [
        "workspace:wks_local:remove:08",
        "workspace:wks_local:remove:+8",
        "workspace:wks_local:remove:0",
        "workspace:wks_local:remove:18446744073709551616",
        "workspace:wks_local:remove:8:1",
        "workspace:wks_foreign:remove:8",
    ] {
        assert!(scoped_removal_identity("wks_local", raw).is_none(), "{raw}");
    }

    for (incumbent_id, pinned, expected_restart_id) in [
        (
            "workspace:wks_local:remove:8",
            false,
            Some("workspace:wks_local:remove-after:2"),
        ),
        ("workspace:wks_local:remove:8", true, None),
        ("workspace:wks_foreign:remove:8", false, None),
        ("workspace:wks_local:remove:9", false, None),
    ] {
        let original = ActiveOpLease::successor(
            None,
            incumbent_id.into(),
            MajorOpKind::RemoveWorkspace,
            "incumbent".into(),
            0,
        )
        .unwrap();
        let incumbent = original
            .take_over("intermediate".into(), original.lease_until_ms)
            .unwrap();
        assert_eq!((incumbent.op_fence, incumbent.originating_fence()), (2, 1));
        let plan = plan_scoped_removal(
            "wks_local",
            WorkspaceStatus::Removing,
            8,
            &incumbent,
            ObservedCustody::Mongo {
                binding_matches: Some(true),
                origin_key_present: true,
            },
            pinned,
            ClaimRequest {
                holder: "replacement".into(),
                now_ms: 180_000,
            },
        );
        match (plan, expected_restart_id) {
            (LeasePlan::Restart(next), Some(expected)) => {
                assert_eq!(next.op_id, expected);
                assert_eq!(next.op_fence, 3);
                assert_eq!(next.originating_fence(), 3);
                assert_eq!(next.deadline_at_ms, 360_000);
            }
            (LeasePlan::Replace(next), None) => {
                assert_eq!(next.op_id, incumbent_id);
                assert_eq!(next.op_fence, 3);
                assert_eq!(next.originating_fence(), 1);
                assert_eq!(next.deadline_at_ms, 180_000);
            }
            _ => panic!("unexpected removal plan for {incumbent_id} (pinned: {pinned})"),
        }
    }
}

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
        doc! { "agents": ["agent-1", 2], "worktrees": [] },
        doc! { "agents": [], "worktrees": ["worktree-1", Bson::Null] },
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
        ClaimPath::Creation(_)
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
fn first_workspace_creation_probe_uses_the_selected_preparing_route() {
    use cma_core_store::workspace_worker_store::scoped_evidence::rules::{
        claim_path, preparing_probe_input, ClaimPath,
    };
    use cma_operation_runner::claim::{workspace_probe, Probe};
    use cma_sandbox_domain::status::WorkspaceStatus;

    let ClaimPath::Creation(preparing) = claim_path(WorkspaceStatus::Preparing) else {
        panic!("Preparing must select creation");
    };
    assert_eq!(
        workspace_probe(preparing_probe_input(
            preparing, false, false, false, 0, 1, None
        )),
        Probe::Start,
    );
    assert_eq!(
        workspace_probe(preparing_probe_input(
            preparing, false, false, true, 0, 1, None
        )),
        Probe::Decline,
    );
    assert_eq!(
        workspace_probe(preparing_probe_input(
            preparing, true, false, false, 0, 1, None
        )),
        Probe::Decode,
    );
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
