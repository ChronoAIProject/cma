use cma_core_store::cleanup_admission::require;
use layer2_core::{
    profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort},
    sandbox::{
        store::{AgentConversationMutation, SandboxStoreError},
        Agent, AgentLogKind, AgentOperationIntent, AgentOperationRecord, AgentOrigin, AgentStatus,
        AgentWorkState, ConversationState, QueuedAgentMessage,
    },
    AgentId, AgentProfileId, RuntimeCapabilities, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use mongodb::bson::{doc, Document};

const NOW: &str = "2026-09-05T00:00:00Z";

fn agent() -> Agent {
    Agent {
        id: AgentId("agt_cleanup".into()),
        worktree_id: WorktreeId("wkt_cleanup".into()),
        workspace_id: WorkspaceId("wks_cleanup".into()),
        sandbox_id: SandboxId("sbx_cleanup".into()),
        owner: SubjectId::new("fixture"),
        creation_key: "manual:cleanup".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_cleanup".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("fixture".into()),
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([]),
        status: AgentStatus::Working,
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: Some("conv_cleanup".into()),
            runtime_generation: Some(3),
            last_seq: 16,
            first_message: None,
            active_turn: Some(7),
            turn_timeout: None,
            operation: None,
            queued_messages: vec![QueuedAgentMessage::new(15, "queued".into(), NOW.into()).unwrap()],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: Some(NOW.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 2,
    }
}

fn mutation(current: &Agent) -> AgentConversationMutation {
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: 2,
        expected_last_seq: 16,
        runtime_generation: 3,
        agent: current.clone(),
        appended_at: NOW.into(),
        agent_logs: vec![],
    }
}

#[test]
fn cleanup_marker_preserves_admitted_work_and_refuses_new_work() {
    let current = agent();
    let mut next = mutation(&current);
    let closed = doc! {"channel_reuse_cleanup_admission": null};
    let executing = doc! {"channel_reuse_cleanup_execution": null};
    assert!(require(&closed, &current, &next).is_ok());
    assert!(matches!(
        require(&executing, &current, &next),
        Err(SandboxStoreError::Conflict)
    ));
    next.agent.conversation.queued_messages.clear();
    assert!(require(&closed, &current, &next).is_ok());
    next.agent
        .conversation
        .queued_messages
        .push(QueuedAgentMessage::new(16, "new".into(), NOW.into()).unwrap());
    assert!(matches!(
        require(&closed, &current, &next),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(require(&Document::new(), &current, &next).is_ok());
}

#[test]
fn cleanup_allows_owner_log_only_for_new_control_on_original_active_turn() {
    let current = agent();
    let mut next = mutation(&current);
    let row = doc! {"channel_reuse_cleanup_admission": true};
    next.agent_logs.push(AgentLogKind::OwnerMessage {
        content: "steer".into(),
    });
    assert!(matches!(
        require(&row, &current, &next),
        Err(SandboxStoreError::Conflict)
    ));
    next.agent.conversation.operation = Some(
        AgentOperationRecord::new(17, 3, 7, AgentOperationIntent::steer("steer"), NOW.into())
            .unwrap(),
    );
    assert!(require(&row, &current, &next).is_ok());
    next.agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .turn_sequence = 8;
    next.agent.conversation.active_turn = Some(8);
    assert!(matches!(
        require(&row, &current, &next),
        Err(SandboxStoreError::Conflict)
    ));
    next.agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .turn_sequence = 7;
    next.agent.conversation.operation.as_mut().unwrap().intent =
        AgentOperationIntent::send_message("new");
    assert!(matches!(
        require(&row, &current, &next),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn command_claim_cannot_bypass_execution_marker() {
    use layer2_core::{ids::AgentCommandId, sandbox::agent_io::CommandClaim};

    let current = agent();
    let mut next = mutation(&current);
    next.command_claim = Some(CommandClaim {
        agent_id: current.id.clone(),
        command_id: AgentCommandId("cmd_fixture".into()),
        holder: "fixture".into(),
        fence: 1,
    });
    next.agent_logs.push(AgentLogKind::OwnerMessage {
        content: "claimed input".into(),
    });
    let closed = doc! {"channel_reuse_cleanup_admission": null};
    let executing = doc! {
        "channel_reuse_cleanup_execution": null,
        "channel_reuse_cleanup_admission": null,
    };
    assert!(require(&closed, &current, &next).is_ok());
    assert!(matches!(
        require(&executing, &current, &next),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn both_removal_filters_name_every_stored_form() {
    use cma_core_store::lifecycle_execution::cleanup::{
        children_under_removal, removal_tombstones,
    };

    assert_eq!(
        removal_tombstones("sbx"),
        doc! {"$or": [
            {"sandbox_id": "sbx"},
            {"record.seal.target.sandbox_id": "sbx"},
            {"record.admission.sandbox_id": "sbx"},
        ]}
    );
    assert_eq!(
        children_under_removal("sbx"),
        doc! {"$and": [
            {"$or": [{"sandbox_id": "sbx"}, {"record.sandbox_id": "sbx"}]},
            {"$or": [
                {"channel_reuse_cleanup_execution": {"$exists": true}},
                {"owned_workspace_cleanup_admission_v1": {"$exists": true}},
            ]},
        ]}
    );
}
