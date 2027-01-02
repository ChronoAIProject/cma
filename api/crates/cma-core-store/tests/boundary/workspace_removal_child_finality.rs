use cma_core_store::workspace_removal_child_finality::rules::{
    child_delete_path, historical_child_delete, ChildDeletePath, ChildWorktree,
};

#[test]
fn child_delete_requires_exact_retained_evidence() {
    let removed = ChildWorktree {
        removed: true,
        agent: Some("agt_1"),
    };
    assert_eq!(
        child_delete_path("agt_1", Some(removed), Some(true), false, false),
        ChildDeletePath::Historical
    );
    for (operation, settlement, finality) in [
        (Some(false), false, false),
        (None, true, false),
        (None, false, true),
    ] {
        assert_eq!(
            child_delete_path("agt_1", Some(removed), operation, settlement, finality),
            ChildDeletePath::Numbered
        );
    }
    for worktree in [
        None,
        Some(ChildWorktree {
            removed: false,
            ..removed
        }),
        Some(ChildWorktree {
            agent: None,
            ..removed
        }),
        Some(ChildWorktree {
            agent: Some("agt_2"),
            ..removed
        }),
    ] {
        assert_eq!(
            child_delete_path("agt_1", worktree, Some(false), true, true),
            ChildDeletePath::Refuse
        );
    }
    assert!(historical_child_delete(Some(0), None));
    assert!(historical_child_delete(Some(0), Some(Some(false))));
    assert!(!historical_child_delete(Some(0), Some(Some(true))));
    assert!(!historical_child_delete(Some(0), Some(None)));
    assert!(!historical_child_delete(None, None));
}

#[test]
fn numbered_finality_reads_only_the_original_qualified_child() {
    use cma_core_store::workspace_removal_child_finality::qualified_child_delete;
    use layer2_core::sandbox::{AgentStatus, Worktree, WorktreeStatus};
    use mongodb::bson::{doc, Bson};

    let mut child = super::retained_decisions::agent();
    child.status = AgentStatus::Deleted;
    child.deleted_at = Some("1970-01-01T00:00:00Z".into());
    let worktree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: child.workspace_id.clone(),
        sandbox_id: child.sandbox_id.clone(),
        owner: child.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/workspace/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "base".into(),
        status: WorktreeStatus::Removed,
        agent_id: Some(child.id.clone()),
        revision: 1,
    };
    let historical = doc! { "op_lease": Bson::Null, "work_pending": false };
    assert!(qualified_child_delete(
        &historical,
        &child,
        Some(&worktree),
        |_, _| panic!("historical evidence does not read numbered finality"),
    ));

    let numbered = doc! {
        "agent_delete_finality": Bson::Null,
        "_id": "agt_fixture",
        "work_pending": false,
    };
    assert!(qualified_child_delete(
        &numbered,
        &child,
        Some(&worktree),
        |row, agent| {
            assert_eq!(row.get_str("_id").ok(), Some("agt_fixture"));
            assert_eq!(agent.id.as_str(), "agt_fixture");
            true
        },
    ));
    assert!(!qualified_child_delete(
        &numbered,
        &child,
        Some(&worktree),
        |_, _| false,
    ));
    assert!(!qualified_child_delete(
        &numbered,
        &child,
        None,
        |_, _| panic!("numbered reader requires a Worktree"),
    ));
    let mut unsettled = child.clone();
    unsettled.requested_stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);
    assert!(!qualified_child_delete(
        &numbered,
        &unsettled,
        Some(&worktree),
        |_, _| panic!("numbered reader requires a settled Agent"),
    ));
    assert!(!qualified_child_delete(
        &doc! { "work_pending": Bson::Null },
        &child,
        Some(&worktree),
        |_, _| panic!("historical evidence does not read numbered finality"),
    ));
}
