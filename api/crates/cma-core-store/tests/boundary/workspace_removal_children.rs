use cma_core_store::workspace_removal_children::rules::{
    paused_removal_reread, paused_removal_reuses_victims, victim_agent_admission,
    victim_backlinks_complete, victims_are_terminal, victims_can_settle_offline,
    victims_name_each_other, VictimAgent, VictimAgentAdmission, VictimWorktree,
};

#[test]
fn victims_keep_exact_pairs_and_finality() {
    let agent = VictimAgent {
        id: "agt_1",
        worktree: "wkt_1",
        status: "ready",
    };
    let worktree = VictimWorktree {
        id: "wkt_1",
        agent: Some("agt_1"),
        status: "ready",
    };
    let deleted = VictimAgent {
        status: "deleted",
        ..agent
    };
    let removed = VictimWorktree {
        status: "removed",
        ..worktree
    };
    assert!(victims_name_each_other(agent, worktree));
    assert_eq!(
        victim_agent_admission(agent, Some(worktree)),
        VictimAgentAdmission::Live
    );
    for other in [
        VictimWorktree {
            id: "wkt_2",
            ..worktree
        },
        VictimWorktree {
            agent: Some("agt_2"),
            ..worktree
        },
        VictimWorktree {
            agent: None,
            ..worktree
        },
    ] {
        assert!(!victims_name_each_other(agent, other));
        assert_eq!(
            victim_agent_admission(agent, Some(other)),
            VictimAgentAdmission::InconsistentLineage
        );
        assert_eq!(
            victim_agent_admission(deleted, Some(other)),
            VictimAgentAdmission::RequireSettledDelete
        );
        assert!(!victims_can_settle_offline(&[agent], &[other]));
    }
    assert_eq!(
        victim_agent_admission(agent, None),
        VictimAgentAdmission::InconsistentLineage
    );

    let free = VictimWorktree {
        id: "wkt_2",
        agent: None,
        status: "removed",
    };
    assert!(victim_backlinks_complete(&[], &[]));
    assert!(victim_backlinks_complete(&[deleted], &[free, removed]));
    assert!(!victim_backlinks_complete(&[], &[free, removed]));
    assert!(!victim_backlinks_complete(
        &[VictimAgent {
            worktree: "wkt_2",
            ..agent
        }],
        &[worktree]
    ));

    assert!(victims_are_terminal(&[], &[]));
    assert!(victims_are_terminal(&[deleted], &[removed, free]));
    assert!(!victims_are_terminal(&[deleted, agent], &[removed]));
    assert!(!victims_are_terminal(&[deleted], &[removed, worktree]));

    assert!(victims_can_settle_offline(&[], &[removed]));
    assert!(victims_can_settle_offline(
        &[deleted, agent],
        &[free, worktree]
    ));
    assert!(!victims_can_settle_offline(&[deleted], &[worktree]));
    assert!(!victims_can_settle_offline(&[], &[removed, worktree]));
}

#[test]
fn removal_children_keep_the_original_refusals_and_order() {
    use cma_core_store::{
        workspace_admission_retry::ApplyError,
        workspace_removal_children::{
            parse_claimed_removal_children, parse_removal_children, victim_lock_filter,
        },
        worktrees::worktree_document,
    };
    use layer2_core::{
        sandbox::{store::SandboxStoreError, Agent, AgentStatus, Worktree, WorktreeStatus},
        AgentId, SubjectId, WorktreeId,
    };
    use mongodb::bson::{doc, Document};

    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
        if let Ok(detail) = row.get_str("fixture_decode_error") {
            return Err(SandboxStoreError::Corrupt(detail.into()));
        }
        let mut agent = super::retained_decisions::agent();
        agent.id = AgentId(row.get_str("_id").unwrap().into());
        agent.worktree_id = WorktreeId(row.get_str("worktree_id").unwrap().into());
        agent.owner = SubjectId(row.get_str("owner").unwrap_or("owner").into());
        if row.get_bool("deleted").unwrap_or(false) {
            agent.status = AgentStatus::Deleted;
            agent.deleted_at = Some("1970-01-01T00:00:00Z".into());
        }
        Ok(agent)
    }
    let workspace = workspace();
    let tree = |id: &str, agent: Option<&str>, status| {
        worktree_document(&Worktree {
            id: WorktreeId(id.into()),
            workspace_id: workspace.id.clone(),
            sandbox_id: workspace.sandbox_id.clone(),
            owner: workspace.owner.clone(),
            name: id.into(),
            path: format!("/home/cma/project/.worktrees/{id}"),
            branch: format!("cma/{id}"),
            base_commit: "base".into(),
            status,
            agent_id: agent.map(|id| AgentId(id.into())),
            revision: 1,
        })
        .unwrap()
    };
    let agent = |id: &str, worktree: &str| doc! { "_id": id, "worktree_id": worktree };
    let unused = |_: &Document, _: &Agent| -> bool { panic!("a live Agent has no Delete") };

    let children = parse_removal_children(
        &workspace,
        vec![
            tree("wkt_2", Some("agt_1"), WorktreeStatus::Ready),
            tree("wkt_1", Some("agt_2"), WorktreeStatus::Ready),
        ],
        vec![agent("agt_2", "wkt_1"), agent("agt_1", "wkt_2")],
        read_agent,
        unused,
    )
    .unwrap_or_else(|_| panic!("both pairs belong to the Workspace"));
    assert_eq!(
        children
            .agents
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["agt_2", "agt_1"],
    );
    let admitted = doc! { "agents": ["agt_1", "agt_2"], "worktrees": ["wkt_1", "wkt_2"] };
    assert_eq!(children.identities(), admitted);
    assert!(children.matches_admitted(Some(&admitted)));
    assert!(children.matches_children(&children));
    assert!(!children.matches_admitted(Some(
        &doc! { "agents": ["agt_2", "agt_1"], "worktrees": ["wkt_1", "wkt_2"] }
    )));
    assert!(!children.is_terminal());
    assert!(children.can_settle_offline());

    let corrupt = |rows: (Vec<Document>, Vec<Document>)| match parse_removal_children(
        &workspace, rows.0, rows.1, read_agent, unused,
    ) {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail))) => detail,
        _ => panic!("the original parser refuses this lineage"),
    };
    let foreign = Worktree {
        id: WorktreeId("wkt_1".into()),
        workspace_id: workspace.id.clone(),
        sandbox_id: workspace.sandbox_id.clone(),
        owner: SubjectId("other".into()),
        name: "wkt_1".into(),
        path: "/home/cma/project/.worktrees/wkt_1".into(),
        branch: "cma/wkt_1".into(),
        base_commit: "base".into(),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    };
    assert_eq!(
        corrupt((vec![worktree_document(&foreign).unwrap()], vec![])),
        "Workspace child Worktree lineage is inconsistent"
    );
    for parse in [parse_removal_children, parse_claimed_removal_children] {
        let fail_first = parse(
            &workspace,
            vec![worktree_document(&foreign).unwrap(), doc! {}],
            vec![doc! {"fixture_decode_error": "later Agent"}],
            read_agent,
            unused,
        );
        assert!(matches!(
            fail_first,
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail)))
                if detail == "Workspace child Worktree lineage is inconsistent"
        ));

        let current = tree("wkt_1", Some("agt_1"), WorktreeStatus::Ready);
        let overwritten = tree("wkt_1", Some("old-agent"), WorktreeStatus::Ready);
        let rows = parse(
            &workspace,
            vec![overwritten.clone(), current.clone()],
            vec![agent("agt_1", "wkt_1")],
            read_agent,
            unused,
        )
        .unwrap_or_else(|_| panic!("the last Worktree is the indexed row"));
        assert_eq!(rows.worktrees.len(), 1);
        assert_eq!(
            rows.worktrees
                .values()
                .next()
                .unwrap()
                .agent_id
                .as_ref()
                .unwrap()
                .as_str(),
            "agt_1"
        );
        assert!(matches!(
            parse(
                &workspace,
                vec![current.clone(), overwritten],
                vec![agent("agt_1", "wkt_1")],
                read_agent,
                unused,
            ),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail)))
                if detail == "Workspace child Agent lineage is inconsistent"
        ));
        assert!(matches!(
            parse(
                &workspace,
                vec![current],
                vec![
                    agent("agt_1", "wkt_1"),
                    doc! {"fixture_decode_error": "first Agent decode failure"},
                    doc! {"fixture_decode_error": "second Agent decode failure"},
                ],
                read_agent,
                unused,
            ),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail)))
                if detail == "first Agent decode failure"
        ));
    }
    for rows in [
        (vec![], vec![agent("agt_1", "wkt_1")]),
        (
            vec![tree("wkt_1", Some("agt_2"), WorktreeStatus::Ready)],
            vec![agent("agt_1", "wkt_1")],
        ),
        (
            vec![tree("wkt_1", Some("agt_1"), WorktreeStatus::Ready)],
            vec![doc! { "_id": "agt_1", "worktree_id": "wkt_1", "owner": "other" }],
        ),
    ] {
        assert_eq!(
            corrupt(rows),
            "Workspace child Agent lineage is inconsistent"
        );
    }

    let conflict = |trees, agents, settled: fn(&Document, &Agent) -> bool| {
        matches!(
            parse_removal_children(&workspace, trees, agents, read_agent, settled),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        )
    };
    let missing = tree("wkt_1", Some("agt_1"), WorktreeStatus::Removed);
    assert!(conflict(vec![missing.clone()], vec![], unused));
    let deleted = doc! {
        "_id": "agt_1", "worktree_id": "wkt_1", "deleted": true, "agent_settled_operation": "op",
    };
    let mut foreign_deleted = deleted.clone();
    foreign_deleted.insert("owner", "other");
    assert_eq!(
        corrupt((vec![missing.clone()], vec![foreign_deleted])),
        "Workspace child Agent lineage is inconsistent"
    );
    for parse in [parse_removal_children, parse_claimed_removal_children] {
        let mut foreign = deleted.clone();
        foreign.insert("owner", "other");
        assert!(matches!(
            parse(
                &workspace,
                vec![missing.clone()],
                vec![foreign],
                read_agent,
                unused
            ),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
        let result = parse(
            &workspace,
            vec![missing.clone()],
            vec![deleted.clone()],
            read_agent,
            |row, agent| {
                row.get_str("agent_settled_operation").ok() == Some("op")
                    && agent.id.as_str() == "agt_1"
            },
        )
        .unwrap_or_else(|_| panic!("the original settled victim is retained"));
        assert!(result.is_terminal());
        assert_eq!(
            result.identities(),
            doc! { "agents": ["agt_1"], "worktrees": ["wkt_1"] }
        );
    }
    assert!(conflict(vec![], vec![deleted.clone()], unused));
    assert!(conflict(
        vec![missing.clone()],
        vec![deleted.clone()],
        |_, _| false
    ));
    let settled = parse_removal_children(
        &workspace,
        vec![missing],
        vec![deleted],
        read_agent,
        |row, _| row.get_str("agent_settled_operation").ok() == Some("op"),
    )
    .unwrap_or_else(|_| panic!("the numbered Delete is settled"));
    assert!(settled.is_terminal());
    assert!(!settled.matches_children(&children));

    let filter = victim_lock_filter(&workspace, "agt_1", 7, "ready")
        .unwrap_or_else(|_| panic!("the revision fits BSON"));
    assert_eq!(
        filter,
        doc! {
            "_id": "agt_1",
            "owner": "owner",
            "sandbox_id": "sbx_lifecycle",
            "workspace_id": "wks_fixture",
            "status": "ready",
            "revision": 7_i64,
        }
    );
    assert!(matches!(
        victim_lock_filter(&workspace, "agt_1", u64::MAX, "ready"),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
}

pub(super) fn workspace() -> layer2_core::sandbox::Workspace {
    use layer2_core::{
        profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot},
        sandbox::{
            Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
        },
        WorkspaceProfileId,
    };
    let sample = super::retained_decisions::agent();
    Workspace {
        id: sample.workspace_id.clone(),
        sandbox_id: sample.sandbox_id.clone(),
        owner: sample.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_removal".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Removing,
        work: WorkspaceWorkState::new("2026-09-05T00:01:00Z".into()),
        next_worktree_number: 3,
        created_at: "2026-09-05T00:00:00Z".into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 2,
    }
}

#[test]
fn the_victim_lists_are_sorted_and_complete() {
    use cma_core_store::workspace_removal_children::RemovalChildren;
    use layer2_core::{
        sandbox::{Agent, Worktree, WorktreeStatus},
        AgentId, WorktreeId,
    };
    use mongodb::bson::doc;

    let workspace = workspace();
    let children = |agents: &[&str], worktrees: &[&str]| RemovalChildren {
        agents: (agents.iter())
            .map(|id| Agent {
                id: AgentId((*id).into()),
                ..super::retained_decisions::agent()
            })
            .collect(),
        worktrees: (worktrees.iter())
            .map(|id| {
                let worktree = Worktree {
                    id: WorktreeId((*id).into()),
                    workspace_id: workspace.id.clone(),
                    sandbox_id: workspace.sandbox_id.clone(),
                    owner: workspace.owner.clone(),
                    name: (*id).into(),
                    path: format!("/home/cma/project/.worktrees/{id}"),
                    branch: format!("cma/{id}"),
                    base_commit: "base".into(),
                    status: WorktreeStatus::Ready,
                    agent_id: None,
                    revision: 1,
                };
                (worktree.id.clone(), worktree)
            })
            .collect(),
    };
    let victims = children(&["agt_3", "agt_1", "agt_2"], &["wkt_2", "wkt_1"]);
    let stored = doc! {
        "agents": ["agt_1", "agt_2", "agt_3"],
        "worktrees": ["wkt_1", "wkt_2"],
    };
    assert_eq!(victims.identities(), stored);
    assert!(victims.matches_admitted(Some(&stored)));
    assert_eq!(
        children(&[], &[]).identities(),
        doc! {"agents": [], "worktrees": []}
    );

    // The order in which the rows were read does not matter.
    let reordered = children(&["agt_2", "agt_3", "agt_1"], &["wkt_1", "wkt_2"]);
    assert!(victims.matches_children(&reordered));
    for other in [
        children(&["agt_1", "agt_2"], &["wkt_1", "wkt_2"]),
        children(&["agt_1", "agt_2", "agt_3", "agt_4"], &["wkt_1", "wkt_2"]),
        children(&["agt_1", "agt_2", "agt_4"], &["wkt_1", "wkt_2"]),
        children(&["agt_1", "agt_2", "agt_3"], &["wkt_1"]),
        children(&["agt_1", "agt_2", "agt_3"], &["wkt_1", "wkt_3"]),
        children(&["agt_1", "agt_2", "agt_3"], &["wkt_1", "wkt_2", "wkt_3"]),
    ] {
        assert!(!victims.matches_children(&other), "{}", other.identities());
        assert!(!other.matches_children(&victims), "{}", other.identities());
    }
}

#[test]
fn paused_removal_reuses_only_an_agentless_terminal_snapshot() {
    let removed = VictimWorktree {
        id: "tree",
        agent: None,
        status: "removed",
    };
    let live = VictimWorktree {
        status: "ready",
        ..removed
    };
    let deleted = VictimAgent {
        id: "agent",
        worktree: "tree",
        status: "deleted",
    };
    assert!(paused_removal_reuses_victims(&[], &[]));
    assert!(paused_removal_reuses_victims(&[], &[removed]));
    assert!(!paused_removal_reuses_victims(&[], &[live]));
    assert!(!paused_removal_reuses_victims(&[deleted], &[removed]));
}

#[test]
fn paused_removal_reread_requires_exact_ids_and_terminal_rows() {
    use cma_operation_runner::removal::RemovalVictims;
    let deleted = VictimAgent {
        id: "agent",
        worktree: "tree",
        status: "deleted",
    };
    let removed = VictimWorktree {
        id: "tree",
        agent: Some("agent"),
        status: "removed",
    };
    let admitted = RemovalVictims {
        agents: &["agent"],
        worktrees: &["tree"],
    };
    let accepted = |agents: &[VictimAgent<'_>], trees: &[VictimWorktree<'_>]| {
        paused_removal_reread(RemovalVictims { ..admitted }, agents, trees)
    };
    assert!(accepted(&[deleted], &[removed]));
    assert!(!accepted(
        &[VictimAgent {
            id: "other-agent",
            ..deleted
        }],
        &[removed]
    ));
    assert!(!accepted(
        &[deleted],
        &[VictimWorktree {
            id: "other-tree",
            ..removed
        }]
    ));
    assert!(!accepted(
        &[VictimAgent {
            status: "deleting",
            ..deleted
        }],
        &[removed]
    ));
    assert!(!accepted(
        &[deleted],
        &[VictimWorktree {
            status: "removing",
            ..removed
        }]
    ));
    assert!(!accepted(&[], &[removed]));
    assert!(!accepted(&[deleted], &[]));
}
