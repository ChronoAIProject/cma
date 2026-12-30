use layer2_core::sandbox::{Agent, AgentStatus};
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};

pub fn agent_fixture() -> Agent {
    use layer2_core::profiles::{
        AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
    };
    use layer2_core::sandbox::{AgentOrigin, AgentWorkState, ConversationState};
    use layer2_core::{AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId};

    let at = "2026-09-05T00:00:00Z";
    Agent {
        id: AgentId("agent-original".into()),
        owner: SubjectId("owner".into()),
        worktree_id: WorktreeId("worktree-original".into()),
        workspace_id: WorkspaceId("workspace-original".into()),
        sandbox_id: SandboxId("sbx_retained".into()),
        creation_key: "reopen-test".into(),
        creation_fingerprint: "f".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agent-profile".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        status: AgentStatus::Paused,
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: Some("conversation-lifecycle-queue".into()),
            runtime_generation: Some(3),
            last_seq: 33,
            turn_timeout: None,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(at.into()),
        failure: None,
        title: None,
        created_at: at.into(),
        updated_at: at.into(),
        ready_at: Some(at.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}
