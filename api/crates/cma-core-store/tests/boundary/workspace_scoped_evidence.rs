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
