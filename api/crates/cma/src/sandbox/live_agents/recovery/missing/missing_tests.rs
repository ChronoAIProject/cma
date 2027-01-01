use super::*;
use crate::sandbox::live_agents::LiveAgentTarget;
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, AgentStore, InMemorySandboxStore};
use layer2_core::sandbox::DurableAgentUpdateRecorder;
use layer2_core::sandbox::{Agent, AgentOrigin, AgentStatus, AgentWorkState, ConversationState};
use layer2_core::{
    AgentId, AgentProfileId, RuntimeCapabilities, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use layer3_adapter::ConversationInputSender;
use std::time::Duration;
use tokio::sync::mpsc;

const ON_DEMAND_ATTACHMENT_TTL: Duration = Duration::from_secs(120);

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
    store: Arc<InMemorySandboxStore>,
    outcome: Result<ReconnectAction, RecoveryError>,
) -> Arc<DurableAgentConnectionLossHandler> {
    let router: Arc<dyn CapacityRecoveryReconnect> = Arc::new(FixedReconnect(outcome));
    DurableAgentConnectionLossHandler::with_capacity_recovery(
        store,
        Arc::new(OnceLock::from(router)),
    )
}

#[tokio::test(start_paused = true)]
async fn repeated_commands_share_the_pending_recovery_until_publication() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Router(AtomicUsize, u64);
    #[async_trait::async_trait]
    impl CapacityRecoveryReconnect for Router {
        async fn route(&self, _: &AgentId) -> Result<ReconnectAction, RecoveryError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(ReconnectAction::Ordinary {
                expected_revision: self.1,
            })
        }
    }

    let store = Arc::new(InMemorySandboxStore::default());
    let registry = LiveAgentRegistry::default();
    let (agent, target) = working_agent(&store).await;
    let router = Arc::new(Router(AtomicUsize::new(0), agent.revision));
    let route: Arc<dyn CapacityRecoveryReconnect> = router.clone();
    let demand = Arc::new(OnDemandAttachments::new(Arc::default()));
    let handler = DurableAgentConnectionLossHandler::with_capacity_and_on_demand(
        store,
        Arc::new(OnceLock::from(route)),
        Some(demand.clone()),
        None,
    );
    for _ in 0..100 {
        handler.missing_attachment(&target, &registry).await;
    }
    assert!(demand.is_requested(&agent.id));
    assert_eq!(router.0.load(Ordering::Relaxed), 1);
    demand.clear(&agent.id);
    handler.missing_attachment(&target, &registry).await;
    assert_eq!(router.0.load(Ordering::Relaxed), 2);
    tokio::time::advance(ON_DEMAND_ATTACHMENT_TTL - Duration::from_secs(1)).await;
    handler.missing_attachment(&target, &registry).await;
    assert_eq!(router.0.load(Ordering::Relaxed), 2);
    tokio::time::advance(Duration::from_secs(1)).await;
    handler.missing_attachment(&target, &registry).await;
    assert_eq!(router.0.load(Ordering::Relaxed), 3);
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

#[test]
fn recovery_candidate_projection_keeps_each_store_field() {
    for (eligible, active_work, context_eligible) in
        [(true, false, false), (false, true, false), (false, false, true)]
    {
        let candidate = AgentConnectionRecoveryCandidate {
            agent_id: AgentId("agent".into()),
            sandbox_id: SandboxId("sandbox".into()),
            conversation_id: "conversation".into(),
            runtime_generation: 11,
            revision: 19,
            recovery_eligible: eligible,
            active_work,
            managed_guidance_revision: 23,
            managed_context_eligible: context_eligible,
        };
        let fields = candidate_fields(&candidate);
        assert_eq!(fields.agent, "agent");
        assert_eq!(fields.sandbox, "sandbox");
        assert_eq!(fields.conversation, "conversation");
        assert_eq!(fields.generation, 11);
        assert_eq!(fields.revision, 19);
        assert_eq!(fields.guidance_revision, 23);
        assert_eq!(fields.eligible, eligible);
        assert_eq!(fields.active_work, active_work);
        assert_eq!(fields.context_eligible, context_eligible);
    }
}
