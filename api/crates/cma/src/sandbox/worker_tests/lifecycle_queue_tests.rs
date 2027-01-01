use super::*;

use crate::sandbox::worker_tests::native_suspension_tests::{
    runtime_image as native_fixture_image, FencedNativeFixture,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentMessageAssembly, AgentMessageOutcome, AgentOperationDelivery,
    AgentOperationError, AgentStatus, AgentUpdateRecorder, QueuedMessageState,
    QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS,
};
use layer2_core::AgentId;
use layer3_adapter::{
    ContentBlock, ConversationInput, ConversationInputSender, ConversationUpdate, PromptIdentity,
    PromptResponse, TurnStopReason,
};
use mongodb::bson::{doc, Document};

#[path = "lifecycle_queue_tests/b3_mongo_contract_tests.rs"]
pub(super) mod b3_mongo_contracts;

#[path = "lifecycle_queue_tests/retained_provider_fixture.rs"]
pub(super) mod retained_provider_fixture;

#[path = "lifecycle_queue_tests/pause_worker_stack_tests.rs"]
mod pause_worker_stack_tests;

mod agent_fixture;
pub(super) use agent_fixture::ready_agent;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_pause_worker_checks_the_original_payer_and_generation() {
    use cma_core_store::credit_standing::{CreditStopAction, CreditStopTarget};

    use crate::store::credit_stop::CreditPauseProgress;

    let fixture = FencedNativeFixture::new().await;
    let image = native_fixture_image();
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let worker = fixture.worker(&image);
    let target = CreditStopTarget {
        sandbox: active.id.clone(),
        sandbox_created_at: active.created_at.clone(),
        runtime_generation: active
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation)
            .unwrap(),
        action: CreditStopAction::Pause,
    };
    let mut stale = target.clone();
    stale.runtime_generation += 1;

    assert_eq!(
        worker
            .drain_and_admit_credit_pause(&fixture.store, &active.owner, &stale)
            .await
            .unwrap(),
        CreditPauseProgress::TargetChanged
    );
    assert_eq!(
        worker
            .drain_and_admit_credit_pause(&fixture.store, &SubjectId::new("other-owner"), &target)
            .await
            .unwrap(),
        CreditPauseProgress::TargetChanged
    );
    assert_eq!(
        worker
            .drain_and_admit_credit_pause(&fixture.store, &active.owner, &target)
            .await
            .unwrap(),
        CreditPauseProgress::StandingUnconfirmed
    );
    assert_eq!(fixture.stored(&active.id).await, active);
    fixture.database().drop().await.unwrap();
}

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
        let created = fixture.create_with_empty_bootstrap_roster().await;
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
    let generation = dispatched.conversation.runtime_generation.unwrap();
    let turn_sequence = dispatched.conversation.active_turn.unwrap();
    let prompt_id = PromptIdentity::new(
        dispatched.conversation.conversation_id.as_deref().unwrap(),
        generation,
        turn_sequence,
    );
    let acknowledged_at = rfc3339_at(dispatched_at + Duration::from_secs(1));
    DurableAgentUpdateRecorder::new(queued.fixture.store.clone())
        .record_update(
            &ready.id,
            generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEndedForPrompt {
                prompt_id,
                response: PromptResponse::new(TurnStopReason::EndTurn),
            },
            acknowledged_at.clone(),
        )
        .await
        .unwrap();
    let pruned = queued.agent().await;
    assert_eq!(pruned.status, AgentStatus::Ready);
    assert_eq!(
        pruned.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::ExecutionObserved
    );
    assert_eq!(
        queued
            .fixture
            .store
            .agent_log(&ready.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|entry| entry.appended_at == acknowledged_at
                && entry.kind == (AgentLogKind::TurnCompleted { turn_sequence }))
            .count(),
        1
    );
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
