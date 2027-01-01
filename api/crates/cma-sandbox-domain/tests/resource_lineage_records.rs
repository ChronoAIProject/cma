//! Which stored records may stand between a target and its Sandbox.
use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_work::AgentWorkState;
use cma_sandbox_domain::resource_access::lineage::{CorruptLineage, ResourceLineage};
use cma_sandbox_domain::resource_access::lineage_rules::{stored_agent_matches, AgentIdentity};
use cma_sandbox_domain::workspace::Workspace;
use cma_sandbox_domain::worktree::Worktree;
use cma_types::resource_access::ResourceTarget;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use sandbox_support::{sandbox, Provider};
use serde_json::json;

mod sandbox_support;

const NOW: &str = "2026-01-02T03:00:00Z";

fn agent() -> Agent {
    serde_json::from_value(json!({
        "id": "agent", "worktree_id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox-a",
        "owner": "owner-a", "creation_key": "creation", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": {
                "isolated_agent": false, "model": "model", "thinking_effort": "high",
                "permission_level": "guarded", "skills": [], "system_prompt": ""
            }
        },
        "status": "ready",
        "conversation": {"last_seq": 9, "conversation_id": "conversation", "runtime_generation": 1},
        "work": AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "ready_at": NOW, "origin": {"type": "manual"}, "revision": 3
    }))
    .unwrap()
}

fn worktree() -> Worktree {
    serde_json::from_value(json!({
        "id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox-a", "owner": "owner-a",
        "name": "main", "path": "/home/cma/project/.worktrees/main", "branch": "main",
        "base_commit": "b".repeat(40), "status": "ready", "agent_id": "agent", "revision": 1
    }))
    .unwrap()
}

fn workspace() -> Workspace {
    serde_json::from_value(json!({
        "id": "workspace", "sandbox_id": "sandbox-a", "owner": "owner-a", "origin": {"type": "manual"},
        "profile": {
            "id": "profile", "revision": 1, "digest": "b".repeat(64),
            "content": {
                "location": {"type": "directory", "name": "project"}, "name": "project",
                "setup_commands": [], "agent_profiles": []
            }
        },
        "name": "project", "path": "/home/cma/project", "source": {"type": "empty"}, "status": "ready",
        "resolved_commit": "b".repeat(40), "work": {"ready_at": NOW, "next_fence": 2, "attempts": 0},
        "next_worktree_number": 2, "created_at": NOW, "revision": 1
    }))
    .unwrap()
}

fn lineage(depth: usize) -> ResourceLineage<Provider> {
    ResourceLineage {
        sandbox: sandbox(),
        workspace: (depth > 0).then(workspace),
        worktree: (depth > 1).then(worktree),
        agent: (depth > 2).then(agent),
    }
}

fn targets() -> [ResourceTarget; 4] {
    [
        ResourceTarget::Sandbox {
            sandbox_id: SandboxId("sandbox-a".into()),
        },
        ResourceTarget::Workspace {
            workspace_id: WorkspaceId("workspace".into()),
        },
        ResourceTarget::Worktree {
            worktree_id: WorktreeId("worktree".into()),
        },
        ResourceTarget::Agent {
            agent_id: AgentId("agent".into()),
        },
    ]
}

/// A change that leaves the Agent assigned but breaks its stored conversation.
fn break_conversation(agent: &mut Agent) {
    agent.conversation.runtime_generation = None;
    assert!(agent.validate_conversation().is_err());
}

#[test]
fn a_target_needs_exactly_its_own_ancestry() {
    for (depth, own) in targets().into_iter().enumerate() {
        for stored in 0..4 {
            let expected = if depth == stored {
                Ok(())
            } else {
                Err(CorruptLineage)
            };
            assert_eq!(lineage(stored).validate(&own), expected);
        }
    }
    let changes: [fn(&mut ResourceLineage<Provider>); 5] = [
        |lineage| lineage.sandbox.revision = 0,
        |lineage| lineage.workspace.as_mut().unwrap().owner = SubjectId("other".into()),
        |lineage| lineage.worktree.as_mut().unwrap().sandbox_id = SandboxId("other".into()),
        |lineage| lineage.agent.as_mut().unwrap().worktree_id = WorktreeId("other".into()),
        |lineage| break_conversation(lineage.agent.as_mut().unwrap()),
    ];
    for change in changes {
        let mut changed = lineage(3);
        change(&mut changed);
        assert_eq!(changed.validate(&targets()[3]), Err(CorruptLineage));
    }
}

#[test]
fn a_stored_agent_must_be_the_assigned_one() {
    let changes: [(fn(&mut Agent), bool); 8] = [
        (|_| {}, true),
        (|agent| agent.id = AgentId("other".into()), false),
        (|agent| agent.owner = SubjectId("other".into()), false),
        (|agent| agent.sandbox_id = SandboxId("other".into()), false),
        (
            |agent| agent.workspace_id = WorkspaceId("other".into()),
            false,
        ),
        (
            |agent| agent.worktree_id = WorktreeId("other".into()),
            false,
        ),
        (|agent| agent.revision = 0, false),
        (break_conversation, false),
    ];
    for (change, own) in changes {
        let mut row = agent();
        change(&mut row);
        let expected = if own { Ok(()) } else { Err(CorruptLineage) };
        assert_eq!(lineage(2).validate_worktree_agent(&row), expected);
        assert_eq!(
            lineage(1).validate_worktree_agent(&row),
            Err(CorruptLineage)
        );
        let parents = ResourceLineage::<Provider>::validate_agent_parent_records;
        assert_eq!(parents(&row, &workspace(), &worktree()), expected);
    }
    let absent = None::<AgentIdentity<'_>>;
    assert!(stored_agent_matches("sandbox", "owner", None, None, absent));
}
