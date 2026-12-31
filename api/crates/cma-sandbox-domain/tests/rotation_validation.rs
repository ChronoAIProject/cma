use cma_sandbox_domain::rotation_records::{SandboxRotationAgentIdentity, SandboxRotationIdentity};
use cma_sandbox_domain::SandboxModelError;
use cma_types::{AgentId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorktreeId};

#[test]
fn rotation_rejects_wrong_identity_and_duplicate_participants() {
    let participant = |agent: &str, conversation: &str| SandboxRotationAgentIdentity {
        agent_id: AgentId(agent.into()),
        workspace_id: WorkspaceId("workspace".into()),
        worktree_id: WorktreeId("worktree".into()),
        conversation_id: conversation.into(),
    };
    let held = SandboxRotationIdentity {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        profile_id: SandboxProfileId("profile".into()),
        profile_revision: 1,
        profile_digest: "a".repeat(64),
        agents: vec![participant("A", "conversation A"), participant("箱", "conversation B")],
    };
    assert_eq!(held.validate(), Ok(()));
    let edits: [fn(&mut SandboxRotationIdentity); 8] = [
        |row| row.profile_revision = 0,
        |row| row.profile_digest.make_ascii_uppercase(),
        |row| row.sandbox_id = SandboxId("\u{2003}".into()),
        |row| row.agents[1].workspace_id = WorkspaceId("\u{2003}".into()),
        |row| row.agents[1].conversation_id = "é".repeat(257),
        |row| row.agents[1].agent_id = AgentId("A".into()),
        |row| row.agents[1].conversation_id = row.agents[0].conversation_id.clone(),
        |row| row.agents.reverse(),
    ];
    for edit in edits {
        let mut changed = held.clone();
        edit(&mut changed);
        assert_eq!(
            changed.validate(),
            Err(SandboxModelError::invalid_value("sandbox.rotation.identity")),
        );
    }

    let mut exact_limit = held;
    exact_limit.agents[1].conversation_id = "é".repeat(256);
    assert_eq!(exact_limit.validate(), Ok(()));
}
