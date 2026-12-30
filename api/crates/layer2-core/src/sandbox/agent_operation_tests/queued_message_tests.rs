use std::sync::Arc;

use layer3_adapter::{ConversationInput, ConversationUpdate, PromptResponse, TurnStopReason};

use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::runtime_update_lifecycle_tests::image;
use crate::sandbox::runtime_update_test_support::native;
use crate::sandbox::store::{AgentLogStore, AgentStore, SandboxStore};
use crate::sandbox::{
    Agent, AgentMessageAssembly, AgentMessageOutcome, AgentOperationDelivery, AgentOperationError,
    AgentOperationService, AgentStatus, AgentTaskStatus, AgentUpdateRecorder,
    DurableAgentUpdateRecorder, InMemorySandboxStore, QueuedMessageState, Sandbox,
    SandboxRotationIdentity, SandboxStatus,
};

use super::fixtures::*;

mod terminal_provenance;

const BEFORE_GRACE: &str = "2026-09-05T00:14:59Z";
const GRACE_ELAPSED: &str = "2026-09-05T00:15:01Z";

#[tokio::test]
async fn lifecycle_queue_fences_exactly_once_without_relogging_owner_input() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry.clone());
    let first = queue(&service, &agent, "first queued message").await;
    queue(&service, &agent, "second queued message").await;
    assert_eq!(
        service
            .dispatch_lifecycle_queued_message(&sandbox, &agent.id, first, LATER.into())
            .await,
        Err(AgentOperationError::StaleWorkAuthority)
    );
    assert!(inputs.lock().unwrap().is_empty());
    let sandbox = publish_active(&store, sandbox).await;

    let receipt = service
        .dispatch_lifecycle_queued_message(&sandbox, &agent.id, first, LATER.into())
        .await
        .unwrap();

    assert_eq!(receipt.delivery, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(receipt.agent.status, AgentStatus::Working);
    assert_eq!(
        receipt
            .agent
            .conversation
            .queued_messages
            .iter()
            .map(|message| message.state)
            .collect::<Vec<_>>(),
        [QueuedMessageState::Delivered, QueuedMessageState::Queued]
    );
    assert!(matches!(
        inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt { content, .. }] if prompt_text(content) == "first queued message"
    ));
    let owner_messages = store
        .agent_log(&agent.id, 0, 20)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                crate::sandbox::AgentLogKind::OwnerMessage { .. }
            )
        })
        .count();
    assert_eq!(owner_messages, 2);
    let progressed = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(progressed, sandbox);
    assert_eq!(registry.resolutions(), 2);
}

#[tokio::test]
async fn identified_terminal_prompt_prunes_only_its_delivered_queue_item() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry);
    let first = queue(&service, &agent, "same payload").await;
    let second = queue(&service, &agent, "same payload").await;
    let sandbox = publish_active(&store, sandbox).await;
    let sent = service
        .dispatch_lifecycle_queued_message(&sandbox, &agent.id, first, LATER.into())
        .await
        .unwrap()
        .agent;
    let retained = sent.conversation.queued_messages[1].clone();
    assert_eq!(retained.sequence, second);
    let generation = sent.conversation.runtime_generation.unwrap();
    let prompt_id = layer3_adapter::PromptIdentity::new(
        sent.conversation.conversation_id.as_deref().unwrap(),
        generation,
        sent.conversation.active_turn.unwrap(),
    );
    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &agent.id,
            generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEndedForPrompt {
                prompt_id,
                response: PromptResponse::new(TurnStopReason::EndTurn),
            },
            LATEST.into(),
        )
        .await
        .unwrap();
    let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(observed.status, AgentStatus::Ready);
    assert_eq!(observed.conversation.queued_messages, vec![retained]);
    assert_eq!(
        observed.conversation.operation.unwrap().state,
        AgentOperationDelivery::ExecutionObserved
    );
    assert!(service
        .dispatch_lifecycle_queued_message(&sandbox, &agent.id, first, LATEST.into())
        .await
        .is_err());
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn waking_message_waits_for_the_published_writer_before_recording_a_turn() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender).fail_on_resolution(1);
    let service = AgentOperationService::new(store.clone(), registry);
    let sequence = queue(&service, &agent, "wake this Agent").await;
    let sandbox = publish_active(&store, sandbox).await;
    let before = store.get_agent(&agent.id).await.unwrap().unwrap();
    let before_log = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert!(matches!(
        service
            .dispatch_lifecycle_queued_message(&sandbox, &agent.id, sequence, LATER.into())
            .await,
        Err(AgentOperationError::RuntimeUnavailable(_))
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), before);
    assert_eq!(
        store.agent_log(&agent.id, 0, 100).await.unwrap(),
        before_log
    );
    assert!(inputs.lock().unwrap().is_empty());
    let sent = service
        .dispatch_lifecycle_queued_message(&sandbox, &agent.id, sequence, LATER.into())
        .await
        .unwrap();
    assert_eq!(sent.delivery, AgentOperationDelivery::WriteConfirmed);
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn lifecycle_queue_pre_write_failure_requeues_the_same_item() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender).fail_on_resolution(2);
    let service = AgentOperationService::new(store.clone(), registry);
    let sequence = queue(&service, &agent, "retry me").await;
    let sandbox = publish_active(&store, sandbox).await;

    assert!(matches!(
        service
            .dispatch_lifecycle_queued_message(&sandbox, &agent.id, sequence, LATER.into())
            .await,
        Err(AgentOperationError::RuntimeUnavailable(_))
    ));

    let stored = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stored.status, AgentStatus::Ready);
    assert_eq!(stored.conversation.active_turn, None);
    assert_eq!(
        stored.conversation.queued_messages[0].state,
        QueuedMessageState::Queued
    );
    assert_eq!(
        stored.conversation.operation.unwrap().state,
        AgentOperationDelivery::PreWriteFailed
    );
    assert!(inputs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn lifecycle_queue_ambiguous_write_waits_for_execution_evidence() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Err(layer3_adapter::AdapterError::Rejected(
        "receipt disappeared".into(),
    )));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry);
    let sequence = queue(&service, &agent, "only once").await;
    let sandbox = publish_active(&store, sandbox).await;

    assert!(matches!(
        service
            .dispatch_lifecycle_queued_message(&sandbox, &agent.id, sequence, LATER.into())
            .await,
        Err(AgentOperationError::DeliveryAmbiguous { .. })
    ));
    let uncertain = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        uncertain.conversation.queued_messages[0].state,
        QueuedMessageState::RecoveryRequired
    );
    assert_eq!(inputs.lock().unwrap().len(), 1);

    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &agent.id,
            3,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            LATEST.into(),
        )
        .await
        .unwrap();

    let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(observed.status, AgentStatus::Ready);
    assert_eq!(
        observed.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::ExecutionObserved
    );
    assert_eq!(
        observed.conversation.queued_messages[0].state,
        QueuedMessageState::Delivered
    );
    assert_eq!(inputs.lock().unwrap().len(), 1);
    let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        AgentTaskStatus::from_log(&observed, &history, false),
        AgentTaskStatus::Completed
    );
    assert_eq!(
        AgentTaskStatus::from_log(&observed, &history, true),
        AgentTaskStatus::Working
    );
    for state in [
        QueuedMessageState::Queued,
        QueuedMessageState::DispatchFenced,
        QueuedMessageState::RecoveryRequired,
    ] {
        let mut outstanding = observed.clone();
        outstanding.conversation.queued_messages[0].state = state;
        assert_eq!(
            AgentTaskStatus::from_log(&outstanding, &history, false),
            AgentTaskStatus::Working,
            "outstanding {state:?} must block completion"
        );
    }
    let mut active = observed.clone();
    active.conversation.active_turn = Some(100);
    assert_eq!(
        AgentTaskStatus::from_log(&active, &history, false),
        AgentTaskStatus::Working
    );
}

#[tokio::test]
async fn lifecycle_queue_rejects_a_non_fifo_sequence_before_runtime_input() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry.clone());
    queue(&service, &agent, "first").await;
    let second = queue(&service, &agent, "second").await;
    let sandbox = publish_active(&store, sandbox).await;
    let before = store.get_agent(&agent.id).await.unwrap().unwrap();

    assert_eq!(
        service
            .dispatch_lifecycle_queued_message(&sandbox, &agent.id, second, LATER.into())
            .await,
        Err(AgentOperationError::Conflict)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(before));
    assert!(inputs.lock().unwrap().is_empty());
    assert_eq!(registry.resolutions(), 0);
}

#[tokio::test]
async fn image_rotation_queues_input_while_an_agent_is_transiently_ready() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::UpdateSandboxImage).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry.clone());

    let outcome = service
        .send_message(&owner(), &agent.id, "wait for rotation".into())
        .await
        .unwrap();

    assert!(matches!(
        outcome,
        AgentMessageOutcome::Queued { sequence: 1, .. }
    ));
    let stored = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stored.status, AgentStatus::Ready);
    assert_eq!(stored.conversation.queued_messages.len(), 1);
    assert_eq!(
        stored.conversation.queued_messages[0].state,
        QueuedMessageState::Queued
    );
    assert!(inputs.lock().unwrap().is_empty());
    assert_eq!(registry.resolutions(), 0);
    assert_eq!(
        sandbox.status,
        SandboxStatus::Rotating,
        "the fixture must exercise rotation routing"
    );
}

#[tokio::test]
async fn abandoned_queue_fence_requires_grace_then_enters_recovery_without_resend() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let inputs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sender = layer3_adapter::ConversationInputSender::spawn(2, {
        let entered = entered.clone();
        let release = release.clone();
        let inputs = inputs.clone();
        move |_| {
            let entered = entered.clone();
            let release = release.clone();
            let inputs = inputs.clone();
            async move {
                inputs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                entered.notify_one();
                release.notified().await;
                Ok(())
            }
        }
    });
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry.clone());
    let sequence = queue(&service, &agent, "write once").await;
    let sandbox = publish_active(&store, sandbox).await;
    let dispatch = tokio::spawn({
        let service = service.clone();
        let sandbox = sandbox.clone();
        let agent_id = agent.id.clone();
        async move {
            service
                .dispatch_lifecycle_queued_message(&sandbox, &agent_id, sequence, LATER.into())
                .await
        }
    });
    entered.notified().await;
    dispatch.abort();
    assert!(dispatch.await.unwrap_err().is_cancelled());
    release.notify_one();
    tokio::task::yield_now().await;

    let fenced = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        fenced.conversation.queued_messages[0].state,
        QueuedMessageState::DispatchFenced
    );
    assert_eq!(
        service
            .recover_stale_lifecycle_queue_dispatch(
                &sandbox,
                &agent.id,
                sequence,
                BEFORE_GRACE.into()
            )
            .await,
        Err(AgentOperationError::Conflict)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), fenced);

    service
        .recover_stale_lifecycle_queue_dispatch(&sandbox, &agent.id, sequence, GRACE_ELAPSED.into())
        .await
        .unwrap();

    let recovered = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(recovered.status, AgentStatus::Working);
    assert_eq!(
        recovered.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(
        recovered.conversation.queued_messages[0].state,
        QueuedMessageState::RecoveryRequired
    );
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    assert_eq!(inputs.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(registry.resolutions(), 2);
}

async fn queue(service: &AgentOperationService, agent: &Agent, text: &str) -> u64 {
    match service
        .send_message(&owner(), &agent.id, text.into())
        .await
        .unwrap()
    {
        AgentMessageOutcome::Queued { sequence, .. } => sequence,
        AgentMessageOutcome::Dispatched(_) => panic!("lifecycle input bypassed the queue"),
    }
}

async fn seed_transition(store: &InMemorySandboxStore, kind: MajorOpKind) -> (Sandbox, Agent) {
    let mut sandbox = native();
    let mut agent = test_agent(AgentStatus::Ready, None);
    agent.sandbox_id = sandbox.id.clone();
    sandbox.updated_at = NOW.into();
    sandbox.last_activity_at = NOW.into();
    let agent_generation = agent.conversation.runtime_generation.unwrap();
    let source_generation = if kind == MajorOpKind::ReviveSandbox {
        agent_generation - 1
    } else {
        agent_generation
    };
    sandbox.lifecycle.runtime_generation_high_water = source_generation;
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(source_generation);
    let admitted = match kind {
        MajorOpKind::ReviveSandbox => {
            let pause = lease(
                sandbox.operation_lease(),
                "queue-pause",
                MajorOpKind::PauseSandbox,
                NOW,
            );
            sandbox.begin_pause(NOW.into(), None, pause).unwrap();
            sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
            sandbox
                .transition(SandboxStatus::Paused, NOW.into(), None)
                .unwrap();
            sandbox.validate().unwrap();
            let admitted = lease(sandbox.operation_lease(), "queue-revive", kind, NOW);
            sandbox.begin_revive(NOW.into(), admitted.clone()).unwrap();
            admitted
        }
        MajorOpKind::UpdateSandboxImage => {
            let target = image('b');
            SandboxRotationIdentity::capture(&sandbox, std::slice::from_ref(&agent)).unwrap();
            assert!(sandbox
                .request_runtime_update(target.clone(), false, NOW.into())
                .unwrap());
            let admitted = lease(sandbox.operation_lease(), "queue-update", kind, NOW);
            sandbox
                .begin_image_rotation(target, NOW.into(), admitted.clone())
                .unwrap();
            admitted
        }
        _ => panic!("queue fixture does not cover {kind:?}"),
    };
    assert_eq!(admitted.op_kind, kind);
    assert_eq!(admitted.phase, OpExecPhase::Executing);
    assert_eq!(sandbox.in_flight_operation(), Some(&admitted));
    sandbox.revision = 1;
    sandbox.validate().unwrap();
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    (sandbox, agent)
}

async fn publish_active(store: &InMemorySandboxStore, mut sandbox: Sandbox) -> Sandbox {
    let revision = sandbox.revision;
    let mut runtime = sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .unwrap()
        .clone();
    let generation = sandbox.lifecycle.runtime_generation_high_water + 1;
    runtime.provision_generation = Some(generation);
    runtime.boot_id = Some("c".repeat(32));
    runtime.bound_at = LATER.into();
    sandbox.validate_resumed_binding(&runtime).unwrap();
    sandbox.lifecycle.suspended_runtime = None;
    sandbox.lifecycle.runtime_generation_high_water = generation;
    sandbox.runtime = Some(runtime);
    sandbox.lifecycle.cancel_operation();
    sandbox
        .transition(SandboxStatus::Active, LATER.into(), None)
        .unwrap();
    sandbox.validate().unwrap();
    store.save_sandbox(revision, sandbox.clone()).await.unwrap();
    sandbox
}
