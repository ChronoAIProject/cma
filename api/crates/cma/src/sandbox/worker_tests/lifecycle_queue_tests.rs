use super::*;

use crate::sandbox::worker_tests::native_suspension_tests::{
    runtime_image as native_fixture_image, FencedNativeFixture,
};
use crate::store::MongoSandboxStore;
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{
    AgentStore, SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
};
use layer2_core::sandbox::{
    Agent, AgentMessageAssembly, AgentMessageOutcome, AgentOperationDelivery, AgentOperationError,
    AgentOrigin, AgentStatus, AgentUpdateRecorder, AgentWorkState, ConversationState,
    QueuedMessageState, QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS,
};
use layer2_core::{AgentId, AgentProfileId, RuntimeCapability};
use layer3_adapter::{
    ContentBlock, ConversationInput, ConversationInputSender, ConversationUpdate, PromptIdentity,
    PromptResponse, TurnStopReason,
};
use mongodb::bson::{doc, Document};

#[path = "lifecycle_queue_tests/b3_mongo_contract_tests.rs"]
pub(super) mod b3_mongo_contracts;

#[path = "lifecycle_queue_tests/retained_provider_fixture.rs"]
pub(super) mod retained_provider_fixture;

struct QueuedRevive {
    fixture: FencedNativeFixture,
    reviving: Sandbox,
    agent_id: AgentId,
    sequence: u64,
    registry: Arc<LiveAgentRegistry>,
}

impl QueuedRevive {
    async fn new(text: &str) -> Self {
        let mut fixture = FencedNativeFixture::new().await;
        let image = native_fixture_image();
        let created = fixture.create().await;
        let active = fixture
            .drive(&created.id, SandboxStatus::Active, &image)
            .await;
        let original = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
        let paused = fixture.pause(&active).await;
        let SandboxLifecycleCommandResult::Accepted(outcome) = fixture
            .store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                paused.id.clone(),
                paused.owner,
                layer2_core::now_rfc3339(),
                SandboxReviveCause::AgentMessage,
            ))
            .await
            .unwrap()
        else {
            panic!("the paused Sandbox must admit a Revive");
        };
        assert_eq!(
            outcome.disposition,
            SandboxLifecycleCommandDisposition::Scheduled
        );
        let reviving = fixture.stored(&paused.id).await;
        assert_eq!(reviving, outcome.sandbox);
        assert_eq!(reviving.status, SandboxStatus::Reviving);
        let registry = Arc::new(LiveAgentRegistry::default());
        let operations = AgentOperationService::new(fixture.store.clone(), registry.clone());
        let AgentMessageOutcome::Queued { agent, sequence } = operations
            .send_message(
                &caller("owner", [Capability::UseOwnSandboxes]),
                &original.id,
                text.into(),
            )
            .await
            .unwrap()
        else {
            panic!("an owner message sent during Revive must be queued");
        };
        assert_eq!(agent.status, AgentStatus::Paused);
        assert_eq!(
            operations
                .dispatch_lifecycle_queued_message(
                    &reviving,
                    &agent.id,
                    sequence,
                    layer2_core::now_rfc3339(),
                )
                .await,
            Err(AgentOperationError::StaleWorkAuthority)
        );
        assert_eq!(
            fixture.store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(fixture.stored(&reviving.id).await, reviving);
        Self {
            fixture,
            reviving,
            agent_id: agent.id,
            sequence,
            registry,
        }
    }

    async fn publish(&self) -> Sandbox {
        let active = self
            .fixture
            .drive(
                &self.reviving.id,
                SandboxStatus::Active,
                &native_fixture_image(),
            )
            .await;
        assert!(active.in_flight_operation().is_none());
        let settled = active.operation_lease().unwrap();
        let admitted = self.reviving.in_flight_operation().unwrap();
        assert_eq!(settled.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(settled.phase, OpExecPhase::Executing);
        assert_eq!(settled.op_id, admitted.op_id);
        assert_eq!(settled.originating_fence(), admitted.op_fence);
        let agent = self.agent().await;
        assert_eq!(agent.status, AgentStatus::Ready);
        assert_eq!(
            agent.conversation.queued_messages[0].sequence,
            self.sequence
        );
        assert_eq!(
            agent.conversation.queued_messages[0].state,
            QueuedMessageState::Queued
        );
        active
    }

    async fn agent(&self) -> Agent {
        self.fixture
            .store
            .get_agent(&self.agent_id)
            .await
            .unwrap()
            .unwrap()
    }

    fn operations(&self) -> Arc<AgentOperationService> {
        AgentOperationService::new(self.fixture.store.clone(), self.registry.clone())
    }

    fn connect(
        &self,
        agent: &Agent,
        input: ConversationInputSender,
    ) -> tokio::sync::mpsc::Sender<ConversationUpdate> {
        let (updates, receiver) = tokio::sync::mpsc::channel(4);
        let attachment = self
            .registry
            .attach(
                agent.id.clone(),
                agent.conversation.conversation_id.clone().unwrap(),
                agent.conversation.runtime_generation.unwrap(),
                agent.work.next_fence,
                agent.capabilities.clone(),
                input,
                receiver,
                DurableAgentUpdateRecorder::new(self.fixture.store.clone()),
            )
            .unwrap();
        self.registry.publish_and_activate(&attachment).unwrap();
        updates
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reopened_agent_settlement_rechecks_promptly_without_duplicate_runtime_work() {
    let text = "queued while the retained conversation reopens";
    let queued = Box::pin(QueuedRevive::new(text)).await;
    let active = queued.publish().await;
    let ready = queued.agent().await;
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let _updates = queued.connect(&ready, recording_sender(inputs.clone()));
    let backend = queued.fixture.runtime_observations();
    let provider_calls = backend.requests().await;
    let rows = queued.fixture.database().collection::<Document>("agents");
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let mut lease = ActiveOpLease::successor(
        None,
        "fixture-reconnect".into(),
        MajorOpKind::RestartAgent,
        "fixture-worker".into(),
        now_ms,
    )
    .unwrap();
    lease.op_fence = ready.operation_fence().checked_add(1).unwrap();
    let filter =
        doc! {"_id": ready.id.as_str(), "revision": i64::try_from(ready.revision).unwrap()};
    let stored_lease = mongodb::bson::serialize_to_document(&lease).unwrap();
    assert_eq!(
        rows.update_one(filter.clone(), doc! {"$set": {"op_lease": &stored_lease}})
            .await
            .unwrap()
            .modified_count,
        1
    );
    let unsettled = queued.agent().await;
    assert_eq!(unsettled.operation_lease(), Some(&lease));
    assert!(!unsettled.work.is_settled());

    let at = SystemTime::now();
    let recheck_at = at + Duration::from_secs(5);
    let operations = queued.operations();
    for before_settlement in [at, recheck_at] {
        assert_eq!(
            operations
                .dispatch_lifecycle_queued_message(
                    &active,
                    &ready.id,
                    queued.sequence,
                    rfc3339_at(before_settlement),
                )
                .await,
            Err(AgentOperationError::Conflict)
        );
        assert_eq!(queued.agent().await, unsettled);
        assert_eq!(queued.fixture.stored(&active.id).await, active);
        assert_eq!(backend.requests().await, provider_calls);
        assert!(inputs.lock().unwrap().is_empty());
    }

    let op_fence = i64::try_from(lease.op_fence).unwrap();
    let mut settling = filter;
    settling.insert("op_lease", stored_lease);
    assert_eq!(
        rows.update_one(
            settling,
            doc! {"$set": {"op_lease": {"op_fence": op_fence}}}
        )
        .await
        .unwrap()
        .modified_count,
        1
    );
    let settled = queued.agent().await;
    assert!(settled.work.is_settled());
    assert_eq!(settled.operation_fence(), lease.op_fence);
    let sent = operations
        .dispatch_lifecycle_queued_message(
            &active,
            &ready.id,
            queued.sequence,
            rfc3339_at(recheck_at),
        )
        .await
        .unwrap();
    assert_eq!(sent.delivery, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(sent.agent.status, AgentStatus::Working);
    assert_eq!(
        sent.agent.conversation.queued_messages[0].state,
        QueuedMessageState::Delivered
    );
    assert!(operations
        .dispatch_lifecycle_queued_message(
            &active,
            &ready.id,
            queued.sequence,
            rfc3339_at(recheck_at)
        )
        .await
        .is_err());
    assert_eq!(queued.agent().await, sent.agent);
    assert_eq!(backend.requests().await, provider_calls);
    assert_prompt(&inputs, &sent.agent, text);
    queued.fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revived_worker_publishes_active_then_delivers_each_queued_message_once() {
    let text = "queued during revive";
    let queued = Box::pin(QueuedRevive::new(text)).await;
    let active = queued.publish().await;
    let ready = queued.agent().await;
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let _updates = queued.connect(&ready, recording_sender(inputs.clone()));
    let operations = queued.operations();
    let dispatched_at = SystemTime::now();
    let receipt = operations
        .dispatch_lifecycle_queued_message(
            &active,
            &ready.id,
            queued.sequence,
            rfc3339_at(dispatched_at),
        )
        .await
        .unwrap();
    assert_eq!(receipt.delivery, AgentOperationDelivery::WriteConfirmed);
    let dispatched = queued.agent().await;
    assert_eq!(dispatched, receipt.agent);
    assert_eq!(dispatched.id, ready.id);
    assert_eq!(dispatched.status, AgentStatus::Working);
    assert_eq!(
        dispatched.conversation.queued_messages[0].state,
        QueuedMessageState::Delivered
    );
    assert_prompt(&inputs, &dispatched, text);
    let acknowledged_at = rfc3339_at(dispatched_at + Duration::from_secs(1));
    DurableAgentUpdateRecorder::new(queued.fixture.store.clone())
        .record_update(
            &ready.id,
            dispatched.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            acknowledged_at.clone(),
        )
        .await
        .unwrap();
    let pruned = queued.agent().await;
    assert!(pruned.conversation.queued_messages.is_empty());
    assert!(operations
        .dispatch_lifecycle_queued_message(&active, &ready.id, queued.sequence, acknowledged_at)
        .await
        .is_err());
    assert_eq!(queued.agent().await, pruned);
    assert_eq!(queued.fixture.stored(&active.id).await, active);
    assert_prompt(&inputs, &dispatched, text);
    queued.fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restarted_worker_retires_an_abandoned_queue_fence_without_resending() {
    let text = "fenced before restart";
    let queued = Box::pin(QueuedRevive::new(text)).await;
    let active = queued.publish().await;
    let ready = queued.agent().await;
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let input = ConversationInputSender::spawn(4, {
        let inputs = inputs.clone();
        let entered = entered.clone();
        let release = release.clone();
        move |input| {
            let inputs = inputs.clone();
            let entered = entered.clone();
            let release = release.clone();
            async move {
                inputs.lock().unwrap().push(input);
                entered.notify_one();
                release.notified().await;
                Ok(())
            }
        }
    });
    let _updates = queued.connect(&ready, input);
    let dispatch_at = SystemTime::now();
    let mut dispatch = tokio::spawn({
        let operations = queued.operations();
        let active = active.clone();
        let sequence = queued.sequence;
        let id = ready.id.clone();
        async move {
            operations
                .dispatch_lifecycle_queued_message(&active, &id, sequence, rfc3339_at(dispatch_at))
                .await
        }
    });
    tokio::select! {
        () = entered.notified() => {}
        result = &mut dispatch => panic!("dispatch returned before runtime acceptance: {result:?}"),
        () = tokio::time::sleep(Duration::from_secs(5)) => panic!("runtime did not receive the prompt"),
    }
    dispatch.abort();
    assert!(dispatch.await.unwrap_err().is_cancelled());
    release.notify_one();

    let fenced = queued.agent().await;
    let message = &fenced.conversation.queued_messages[0];
    assert_eq!(message.state, QueuedMessageState::DispatchFenced);
    assert_eq!(message.dispatch_fenced_at, Some(rfc3339_at(dispatch_at)));
    assert_prompt(&inputs, &fenced, text);

    let store = Arc::new(
        MongoSandboxStore::open(
            queued.fixture.database().client(),
            queued.fixture.database().name(),
        )
        .await
        .unwrap(),
    );
    let restarted = AgentOperationService::new(store, queued.registry.clone());
    assert_eq!(QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS, 15 * 60);
    let deadline = dispatch_at + Duration::from_secs(QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS);
    assert_eq!(
        restarted
            .recover_stale_lifecycle_queue_dispatch(
                &active,
                &ready.id,
                queued.sequence,
                rfc3339_at(deadline - Duration::from_secs(1)),
            )
            .await,
        Err(AgentOperationError::Conflict)
    );
    assert_eq!(queued.agent().await, fenced);
    restarted
        .recover_stale_lifecycle_queue_dispatch(
            &active,
            &ready.id,
            queued.sequence,
            rfc3339_at(deadline),
        )
        .await
        .unwrap();
    let recovered = queued.agent().await;
    assert_eq!(recovered.status, AgentStatus::Working);
    assert_eq!(
        recovered.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(
        recovered.conversation.queued_messages[0].state,
        QueuedMessageState::RecoveryRequired
    );
    assert!(restarted
        .dispatch_lifecycle_queued_message(
            &active,
            &ready.id,
            queued.sequence,
            rfc3339_at(deadline)
        )
        .await
        .is_err());
    assert_eq!(queued.agent().await, recovered);
    assert_eq!(queued.fixture.stored(&active.id).await, active);
    assert_prompt(&inputs, &recovered, text);
    queued.fixture.finish().await;
}

fn recording_sender(inputs: Arc<Mutex<Vec<ConversationInput>>>) -> ConversationInputSender {
    ConversationInputSender::spawn(4, move |input| {
        inputs.lock().unwrap().push(input);
        async { Ok(()) }
    })
}

fn assert_prompt(inputs: &Mutex<Vec<ConversationInput>>, agent: &Agent, text: &str) {
    let conversation = &agent.conversation;
    let expected_id = PromptIdentity::new(
        conversation.conversation_id.as_deref().unwrap(),
        conversation.runtime_generation.unwrap(),
        conversation.operation.as_ref().unwrap().turn_sequence,
    );
    assert!(matches!(
        inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt { content, prompt_id }]
            if *content == [ContentBlock::from(text)] && *prompt_id == expected_id
    ));
}

pub(super) fn ready_agent(sandbox: &Sandbox, now: SystemTime) -> Agent {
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
