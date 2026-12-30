use cma_core_store::{
    conversation_checkpoint_storage::FIELD,
    conversation_message_store::{
        commit_live, decode_snapshot, rules::*, snapshot_filter, Authority,
    },
};
use layer2_core::{
    profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort},
    sandbox::{
        store::{AgentConversationMutation, AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentOrigin, AgentStatus, AgentUpdateOutcome, AgentWorkState, ConversationState,
    },
    AgentId, AgentProfileId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use mongodb::bson::{doc, Document};

#[test]
fn checkpoint_and_snapshot_share_the_agent_lookup_key() {
    assert_eq!(
        snapshot_filter(&AgentId("agent-snapshot".into())),
        doc! {"_id": "agent-snapshot"},
    );
}

#[test]
fn missing_row_skips_both_decoders_and_agent_refusal_wins() {
    fn unexpected(_: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("missing row reached the Agent decoder")
    }

    fn refuse_agent(_: &Document) -> Result<Agent, SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }

    assert!(decode_snapshot(None, unexpected).unwrap().is_none());
    let invalid_checkpoint = doc! {FIELD: false};
    assert!(matches!(
        decode_snapshot(Some(&invalid_checkpoint), refuse_agent),
        Err(SandboxStoreError::Conflict),
    ));
}

#[test]
fn only_live_mutations_prepare_adoption() {
    assert_eq!(
        commit_plan(Publication::Live, true),
        CommitPlan {
            platform_lock: true,
            prepare_adoption: true,
            expect_agent_on_readback: true,
        }
    );
    assert_eq!(
        commit_plan(Publication::Live, false),
        CommitPlan {
            platform_lock: false,
            prepare_adoption: false,
            expect_agent_on_readback: true,
        }
    );
    assert_eq!(
        commit_plan(Publication::Capacity, true),
        CommitPlan {
            platform_lock: true,
            prepare_adoption: false,
            expect_agent_on_readback: true,
        }
    );
    assert_eq!(
        commit_plan(Publication::Other, true),
        CommitPlan {
            platform_lock: true,
            prepare_adoption: false,
            expect_agent_on_readback: false,
        }
    );
}

#[tokio::test]
async fn live_checkpoint_forwards_exact_update_and_returns_the_transaction_result() {
    let now = "2026-01-01T00:00:00Z";
    let agent = Agent {
        id: AgentId("agent-snapshot".into()),
        worktree_id: WorktreeId("worktree-snapshot".into()),
        workspace_id: WorkspaceId("workspace-snapshot".into()),
        sandbox_id: SandboxId("sandbox-snapshot".into()),
        owner: SubjectId::new("snapshot-owner"),
        creation_key: "snapshot-creation".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("snapshot-profile".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        },
        capabilities: Default::default(),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            observations: Default::default(),
            settings: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            conversation_id: Some("native-snapshot".into()),
            runtime_generation: Some(3),
            last_seq: 7,
            first_message: None,
            active_turn: None,
            turn_timeout: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(now.into()),
        failure: None,
        title: None,
        created_at: now.into(),
        updated_at: now.into(),
        ready_at: Some(now.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 4,
    };
    let previous = AgentMessageCheckpoint {
        version: 1,
        update_id: "93111111-1111-4111-8111-111111111112".into(),
        update_fingerprint: "c".repeat(64),
        native_conversation_id: "native-snapshot".into(),
        runtime_generation: 3,
        active_turn: None,
        after_seq: 7,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    };
    let next = AgentMessageCheckpoint {
        update_id: "93111111-1111-4111-8111-111111111113".into(),
        after_seq: 8,
        ..previous.clone()
    };
    let mut next_agent = agent.clone();
    next_agent.revision = 5;
    next_agent.conversation.last_seq = 8;
    let mutation = AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision: 4,
        expected_last_seq: 7,
        runtime_generation: 3,
        agent: next_agent.clone(),
        appended_at: now.into(),
        agent_logs: Vec::new(),
    };
    let mut calls = 0;
    let result = commit_live(
        agent.clone(),
        Some(previous.clone()),
        next.clone(),
        Some(mutation),
        |current, from, to, update, authority| {
            calls += 1;
            assert!(matches!(authority, Authority::Live));
            assert_eq!(current, agent);
            assert_eq!(from, Some(previous));
            assert_eq!(to, next);
            let update = update.expect("live publication carries its update");
            assert_eq!(update.agent, next_agent);
            assert_eq!(update.expected_agent_revision, 4);
            assert_eq!(update.expected_last_seq, 7);
            assert_eq!(update.runtime_generation, 3);
            std::future::ready(Err(SandboxStoreError::Conflict))
        },
    )
    .await;
    assert_eq!(calls, 1);
    assert!(matches!(result, Err(SandboxStoreError::Conflict)));
}
