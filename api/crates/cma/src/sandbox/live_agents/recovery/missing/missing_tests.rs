use super::*;
use crate::sandbox::live_agents::LiveAgentTarget;
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{AgentLifecycleStore, AgentStore, InMemorySandboxStore};
use layer2_core::sandbox::DurableAgentUpdateRecorder;
use layer2_core::sandbox::{Agent, AgentOrigin, AgentStatus, AgentWorkState, ConversationState};
use layer2_core::{
    AgentId, AgentProfileId, RuntimeCapabilities, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use layer3_adapter::ConversationInputSender;
use tokio::sync::mpsc;

struct FixedReconnect(Result<ReconnectAction, RecoveryError>);

#[async_trait::async_trait]
impl CapacityRecoveryReconnect for FixedReconnect {
    async fn route(&self, _: &AgentId) -> Result<ReconnectAction, RecoveryError> {
        self.0.clone()
    }
}

async fn working_agent(store: &InMemorySandboxStore) -> (Agent, AgentRuntimeTarget) {
    let now = "2026-09-06T00:00:00Z";
    let mut agent = Agent {
        id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        workspace_id: WorkspaceId::generate(),
        sandbox_id: SandboxId::generate(),
        owner: SubjectId::new("owner"),
        creation_key: "missing-test-key".into(),
        creation_fingerprint: "b".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_missing_test".into()),
            revision: 1,
            digest: "c".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("test-model".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Autonomous,
                skills: Vec::new(),
                system_prompt: "Test precisely.".into(),
            },
        },
        capabilities: RuntimeCapabilities::default(),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("conv-missing".into()),
            runtime_generation: Some(1),
            last_seq: 0,
            first_message: None,
            active_turn: None,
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
        revision: 1,
    };
    store.create_agent(agent.clone()).await.unwrap();
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(2);
    agent.revision = 2;
    store.save_agent(1, agent.clone()).await.unwrap();
    let target = AgentRuntimeTarget {
        agent_id: agent.id.clone(),
        conversation_id: "conv-missing".into(),
        runtime_generation: 1,
    };
    (agent, target)
}

fn handler(
    store: Arc<dyn AgentLifecycleStore>,
    outcome: Result<ReconnectAction, RecoveryError>,
) -> Arc<DurableAgentConnectionLossHandler> {
    let router: Arc<dyn CapacityRecoveryReconnect> = Arc::new(FixedReconnect(outcome));
    DurableAgentConnectionLossHandler::with_capacity_recovery(
        store,
        Arc::new(OnceLock::from(router)),
    )
}

#[tokio::test]
async fn schedule_missing_binds_ordinary_revision_and_distinguishes_recovery_errors() {
    let store = Arc::new(InMemorySandboxStore::default());
    let registry = Arc::new(LiveAgentRegistry::default());
    let (agent, target) = working_agent(&store).await;

    let current = handler(
        store.clone(),
        Ok(ReconnectAction::Ordinary {
            expected_revision: agent.revision,
        }),
    );
    let mut replaced = AgentRuntimeTarget {
        runtime_generation: target.runtime_generation + 1,
        ..target.clone()
    };
    assert_eq!(
        current.schedule_missing(&replaced, &registry).await,
        MissingRecovery::Superseded
    );
    replaced.runtime_generation = target.runtime_generation;
    replaced.conversation_id = "different-conversation".into();
    assert_eq!(
        current.schedule_missing(&replaced, &registry).await,
        MissingRecovery::Superseded
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    assert_eq!(
        current.schedule_missing(&target, &registry).await,
        MissingRecovery::ReconciliationPending
    );
    assert!(registry.unresolved_reason(&target).is_some());
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);

    // Stale or mismatched Ordinary revision never schedules PublishConnection.
    let stale = handler(
        store.clone(),
        Ok(ReconnectAction::Ordinary {
            expected_revision: agent.revision + 1,
        }),
    );
    assert_eq!(
        stale.schedule_missing(&target, &registry).await,
        MissingRecovery::Superseded
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );

    // InvalidEvidence, Unavailable, and Deferred stay fail-closed and distinct.
    assert_eq!(
        handler(store.clone(), Err(RecoveryError::InvalidEvidence))
            .schedule_missing(&target, &registry)
            .await,
        MissingRecovery::CapacityInvalidEvidence
    );
    assert_eq!(
        handler(store.clone(), Err(RecoveryError::Unavailable))
            .schedule_missing(&target, &registry)
            .await,
        MissingRecovery::CapacityUnavailable
    );
    assert_eq!(
        handler(store.clone(), Ok(ReconnectAction::Deferred))
            .schedule_missing(&target, &registry)
            .await,
        MissingRecovery::CapacityDeferred
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );

    // A recovery which has already completed is observed exactly once. The
    // live attachment keeps the original Agent, conversation and generation.
    let recovered = handler(store.clone(), Ok(ReconnectAction::Recovered));
    assert_eq!(
        recovered.schedule_missing(&target, &registry).await,
        MissingRecovery::AlreadyScheduled
    );
    let live_target = LiveAgentTarget {
        agent_id: target.agent_id.clone(),
        conversation_id: target.conversation_id.clone(),
        runtime_generation: target.runtime_generation,
    };
    let (_updates, receiver) = mpsc::channel(1);
    let attachment = registry
        .attach(
            live_target.agent_id.clone(),
            live_target.conversation_id.clone(),
            live_target.runtime_generation,
            1,
            agent.capabilities.clone(),
            ConversationInputSender::spawn(1, |_| async { Ok(()) }),
            receiver,
            DurableAgentUpdateRecorder::new(store.clone()),
        )
        .unwrap();
    registry.publish_and_activate(&attachment).unwrap();
    let replacement = handler(store.clone(), Err(RecoveryError::Unavailable));
    assert_eq!(
        replacement.schedule_missing(&target, &registry).await,
        MissingRecovery::Attached
    );
    assert!(registry.recovery_attachment_is_active(&live_target, 1));
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn exact_ordinary_recovery_reconciles_the_same_receiver_once() {
    use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let mut fixture = Fixture::new(client).await;
    let admitted = fixture.admit("ordinary-receiver-recovery", None).await;
    fixture.run_startup(&admitted.id).await;
    let agent = fixture.stored(&admitted.id).await;
    assert_eq!(agent.status, AgentStatus::Ready);
    assert!(agent.operation_lease().is_none());
    let live = LiveAgentTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    };
    let target = AgentRuntimeTarget {
        agent_id: live.agent_id.clone(),
        conversation_id: live.conversation_id.clone(),
        runtime_generation: live.runtime_generation,
    };
    let original = fixture
        .registry()
        .published_attachment(&live)
        .unwrap()
        .identity();
    let owner = fixture.authority(&agent).await;
    fixture.detach(&owner);
    assert!(!fixture.is_attached(&live));
    assert!(fixture.wake.is_empty());
    let runtime = fixture.runtime_snapshot().await;
    assert_eq!(fixture.open_calls(), 1);

    let ordinary = handler(
        Arc::new(fixture.store().clone()),
        Ok(ReconnectAction::Ordinary {
            expected_revision: agent.revision,
        }),
    );
    assert_eq!(
        ordinary.schedule_missing(&target, fixture.registry()).await,
        MissingRecovery::ReconciliationPending
    );
    assert_eq!(fixture.stored(&agent.id).await, agent);
    assert!(!fixture.is_attached(&live));
    assert!(fixture.wake.is_empty());

    assert_eq!(fixture.reconcile_connections().await, 1);
    let recovered = fixture
        .registry()
        .published_attachment(&live)
        .unwrap()
        .identity();
    assert_eq!(recovered.agent_id, original.agent_id);
    assert_eq!(recovered.conversation_id, original.conversation_id);
    assert_eq!(recovered.runtime_generation, original.runtime_generation);
    assert_eq!(recovered.authority_fence, original.authority_fence);
    assert_ne!(recovered.nonce, original.nonce);
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);

    assert_eq!(
        ordinary.schedule_missing(&target, fixture.registry()).await,
        MissingRecovery::Attached
    );
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert_eq!(
        fixture
            .registry()
            .published_attachment(&live)
            .unwrap()
            .identity(),
        recovered
    );
    assert!(fixture.wake.is_empty());
    assert!(fixture.command(&agent).await.is_none());
    assert_eq!(fixture.stored(&agent.id).await, agent);
    assert_eq!(fixture.open_calls(), 1);
    assert_eq!(fixture.runtime_snapshot().await, runtime);
    fixture.database.drop().await.unwrap();
}
