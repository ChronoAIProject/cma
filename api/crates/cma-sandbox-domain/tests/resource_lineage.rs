use cma_sandbox_domain::resource_access::lineage_rules::{
    assigned_agent_matches, lineage_ancestry_matches, lineage_target_matches, orphan_parents_match,
    AgentIdentity, LineageRoot, WorkspaceIdentity, WorktreeIdentity,
};
use cma_types::resource_access::ResourceTarget;
use cma_types::{AgentId, SandboxId, WorkspaceId, WorktreeId};

#[test]
fn lineage_rules_preserve_exact_parents_and_target_depth() {
    let root = LineageRoot {
        id: "sbx",
        owner: "owner",
        revision: 1,
    };
    let space = WorkspaceIdentity {
        id: "ws",
        owner: "owner",
        sandbox_id: "sbx",
        revision: 1,
    };
    let tree = WorktreeIdentity {
        id: "wt",
        owner: "owner",
        sandbox_id: "sbx",
        workspace_id: "ws",
        assigned_agent: Some("agt"),
        revision: 1,
    };
    let agent = AgentIdentity {
        id: "agt",
        owner: "owner",
        sandbox_id: "sbx",
        workspace_id: "ws",
        worktree_id: "wt",
        revision: 1,
    };
    assert!(lineage_ancestry_matches(root, None, None));
    assert!(lineage_ancestry_matches(root, Some(space), Some(tree)));
    assert!(!lineage_ancestry_matches(root, None, Some(tree)));
    assert!(!lineage_ancestry_matches(
        LineageRoot {
            owner: "\u{2003}",
            ..root
        },
        None,
        None
    ));
    assert!(!lineage_ancestry_matches(
        LineageRoot {
            revision: 0,
            ..root
        },
        None,
        None
    ));
    assert!(!lineage_ancestry_matches(
        root,
        Some(WorkspaceIdentity {
            owner: "other",
            ..space
        }),
        Some(tree)
    ));
    assert!(!lineage_ancestry_matches(
        root,
        Some(space),
        Some(WorktreeIdentity {
            workspace_id: "other",
            ..tree
        })
    ));
    assert!(assigned_agent_matches(
        root.id,
        root.owner,
        Some(space),
        Some(tree),
        agent
    ));
    assert!(!assigned_agent_matches(
        root.id,
        root.owner,
        Some(space),
        Some(tree),
        AgentIdentity {
            revision: 0,
            ..agent
        }
    ));
    assert!(!assigned_agent_matches(
        root.id,
        root.owner,
        Some(space),
        Some(WorktreeIdentity {
            assigned_agent: None,
            ..tree
        }),
        agent
    ));
    assert!(!assigned_agent_matches(
        root.id,
        root.owner,
        Some(space),
        Some(tree),
        AgentIdentity {
            owner: "other",
            ..agent
        }
    ));
    assert!(orphan_parents_match(agent, space, tree));
    assert!(!orphan_parents_match(
        agent,
        WorkspaceIdentity {
            revision: 0,
            ..space
        },
        tree
    ));
    assert!(!orphan_parents_match(
        agent,
        space,
        WorktreeIdentity {
            sandbox_id: "other",
            ..tree
        }
    ));
    assert!(!orphan_parents_match(
        agent,
        space,
        WorktreeIdentity {
            revision: 0,
            ..tree
        }
    ));

    let sbx = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sbx".into()),
    };
    let ws = ResourceTarget::Workspace {
        workspace_id: WorkspaceId("ws".into()),
    };
    let wt = ResourceTarget::Worktree {
        worktree_id: WorktreeId("wt".into()),
    };
    let agt = ResourceTarget::Agent {
        agent_id: AgentId("agt".into()),
    };
    assert!(lineage_target_matches(&sbx, "sbx", None, None, None));
    assert!(!lineage_target_matches(&sbx, "other", None, None, None));
    assert!(!lineage_target_matches(&sbx, "sbx", Some("ws"), None, None));
    assert!(lineage_target_matches(&ws, "sbx", Some("ws"), None, None));
    assert!(!lineage_target_matches(
        &ws,
        "sbx",
        Some("ws"),
        Some("wt"),
        None
    ));
    assert!(lineage_target_matches(
        &wt,
        "sbx",
        Some("ws"),
        Some("wt"),
        None
    ));
    assert!(!lineage_target_matches(
        &wt,
        "sbx",
        Some("ws"),
        Some("wt"),
        Some("agt")
    ));
    assert!(lineage_target_matches(
        &agt,
        "sbx",
        Some("ws"),
        Some("wt"),
        Some("agt")
    ));
    assert!(!lineage_target_matches(
        &agt,
        "sbx",
        Some("ws"),
        Some("wt"),
        Some("another")
    ));
}
