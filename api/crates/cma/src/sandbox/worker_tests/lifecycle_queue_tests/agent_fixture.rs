use super::*;
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::{AgentOrigin, AgentWorkState, ConversationState};
use layer2_core::{AgentProfileId, RuntimeCapability};

pub(in crate::sandbox::worker_tests) fn ready_agent(sandbox: &Sandbox, now: SystemTime) -> Agent {
    let stamp = rfc3339_at(now);
    Agent {
        id: AgentId::generate(),
        worktree_id: layer2_core::WorktreeId::generate(),
        workspace_id: layer2_core::WorkspaceId::generate(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        creation_key: "lifecycle-queue-agent".into(),
        creation_fingerprint: "f".repeat(64),
        profile: queue_agent_profile(),
        capabilities: layer2_core::RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("conversation-lifecycle-queue".into()),
            runtime_generation: Some(3),
            last_seq: 0,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(stamp.clone()),
        failure: None,
        title: None,
        created_at: stamp.clone(),
        updated_at: stamp.clone(),
        ready_at: Some(stamp),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

fn queue_agent_profile() -> AgentProfileSnapshot {
    AgentProfileSnapshot {
        id: AgentProfileId::generate(),
        revision: 1,
        digest: "d".repeat(64),
        content: AgentProfileContent {
            isolated_agent: false,
            model: Some("gpt-test".into()),
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Autonomous,
            skills: Vec::new(),
            system_prompt: "Be exact.".into(),
        },
    }
}
