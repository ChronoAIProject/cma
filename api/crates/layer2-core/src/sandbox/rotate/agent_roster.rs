use cma_sandbox_domain::rotation_agent_roster::{RotationAgent, rotation_agent_roster};

use super::{SandboxModelError, SandboxRotationAgentIdentity, invalid_rotation_identity};

// formal: open — Preserve all four fields at every original roster position.
pub(super) fn validate_rotation_agent_roster(
    agents: &[SandboxRotationAgentIdentity],
) -> Result<(), SandboxModelError> {
    let rows: Vec<_> = agents
        .iter()
        .map(|agent| RotationAgent {
            agent: agent.agent_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            worktree: agent.worktree_id.as_str(),
            conversation: &agent.conversation_id,
        })
        .collect();
    rotation_agent_roster(&rows)
        .then_some(())
        .ok_or_else(invalid_rotation_identity)
}

#[cfg(test)]
#[test]
fn original_roster_keeps_scope_and_rejects_a_duplicate_at_the_tail() {
    use super::super::SandboxRotationIdentity;
    use crate::{AgentId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorktreeId};

    let row = |id: &str, conversation: &str| SandboxRotationAgentIdentity {
        agent_id: AgentId(id.into()),
        workspace_id: WorkspaceId("workspace".into()),
        worktree_id: WorktreeId(format!("tree-{id}")),
        conversation_id: conversation.into(),
    };
    let mut saved = SandboxRotationIdentity {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        profile_id: SandboxProfileId("profile".into()),
        profile_revision: 1,
        profile_digest: "a".repeat(64),
        agents: vec![row("a", "z"), row("b", "a"), row("c", "m")],
    };
    assert_eq!(saved.validate(), Ok(()));
    saved.agents[2].conversation_id = "z".into();
    assert_eq!(saved.validate(), Err(invalid_rotation_identity()));
    saved.agents[2].conversation_id = "m".into();
    saved.agents.swap(0, 1);
    assert_eq!(saved.validate(), Err(invalid_rotation_identity()));
    saved.agents.swap(0, 1);
    saved.agents[1].workspace_id = WorkspaceId(" ".into());
    assert_eq!(saved.validate(), Err(invalid_rotation_identity()));
}
