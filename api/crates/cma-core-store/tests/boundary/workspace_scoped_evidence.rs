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
