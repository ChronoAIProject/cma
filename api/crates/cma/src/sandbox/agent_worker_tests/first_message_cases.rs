use super::*;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    AgentSlot, ConversationChannel, ConversationInput, PromptIdentity, RuntimeObservation,
};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug)]
pub(super) struct ReceivedPrompt {
    pub(super) slot: AgentSlot,
    pub(super) conversation_id: String,
    pub(super) identity: PromptIdentity,
    pub(super) content: Vec<layer3_adapter::ContentBlock>,
}

#[derive(Clone)]
pub(super) struct StartupPromptReceiver {
    memory: InMemoryHostedBackend,
    prompts: Arc<Mutex<Vec<ReceivedPrompt>>>,
    lose_prompt_reply: Arc<AtomicBool>,
}

impl StartupPromptReceiver {
    pub(super) fn new(memory: InMemoryHostedBackend) -> Self {
        Self {
            memory,
            prompts: Arc::new(Mutex::new(Vec::new())),
            lose_prompt_reply: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn prompts(&self) -> Vec<ReceivedPrompt> {
        self.prompts.lock().unwrap().clone()
    }

    pub(super) fn lose_next_prompt_reply(&self) {
        self.lose_prompt_reply.store(true, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl HostedBackend for StartupPromptReceiver {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.memory.provision(request).await
    }

    async fn adopt(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.memory.adopt(runtime, request).await
    }

    async fn exchange(
        &self,
        runtime: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.memory.exchange(runtime, request).await
    }

    async fn exchange_mutation(
        &self,
        runtime: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.memory.exchange_mutation(runtime, request).await
    }

    async fn attach_agent(
        &self,
        runtime: &RuntimeHandle,
        slot: &AgentSlot,
        fence: u64,
        conversation: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let mut channel = self
            .memory
            .attach_agent(runtime, slot, fence, conversation, cwd, settings, updates)
            .await?;
        let input = channel.input;
        let prompts = self.prompts.clone();
        let lose_prompt_reply = self.lose_prompt_reply.clone();
        let slot = slot.clone();
        let conversation = conversation.to_owned();
        channel.input = ConversationInputSender::spawn(1, move |message| {
            let input = input.clone();
            let prompts = prompts.clone();
            let lose_prompt_reply = lose_prompt_reply.clone();
            let slot = slot.clone();
            let conversation_id = conversation.clone();
            async move {
                if let ConversationInput::RecoverablePrompt { prompt_id, content } = &message {
                    input.send(message.clone()).await?;
                    prompts.lock().unwrap().push(ReceivedPrompt {
                        slot,
                        conversation_id,
                        identity: prompt_id.clone(),
                        content: content.clone(),
                    });
                    if lose_prompt_reply.swap(false, Ordering::SeqCst) {
                        return Err(AdapterError::Unavailable(
                            "fixture lost the native prompt acknowledgement".into(),
                        ));
                    }
                    return Ok(());
                }
                input.send(message).await
            }
        });
        Ok(channel)
    }

    async fn teardown(&self, runtime: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.memory.teardown(runtime).await
    }
}

pub(super) async fn recover_startup_attachment(
    fixture: &mut super::first_message_contention_tests::scoped_startup::Fixture,
    ready: &Agent,
    authority: &layer2_core::agent_ownership::Authority,
    command_id: &layer2_core::AgentCommandId,
) {
    fixture.harness.registry.detach_owner(&authority.token);
    let original_command = fixture.command(ready).await.unwrap();
    let release = original_command.get_i64("startup_release_fence").unwrap();
    let worker = super::sdk_conformance_tests::command_worker_for_startup(
        &fixture.harness,
        "waiting-for-retained-attachment",
    )
    .await;
    authority
        .run(worker.run_one(command_id))
        .await
        .unwrap()
        .unwrap();
    assert!(fixture.receiver.prompts().is_empty());
    assert!(fixture.wake.is_empty());
    let awaiting_attachment = fixture.command(ready).await.unwrap();
    assert_eq!(awaiting_attachment.get("_id"), original_command.get("_id"));
    assert_eq!(
        awaiting_attachment
            .get_i64("startup_release_fence")
            .unwrap(),
        release
    );
    assert_eq!(awaiting_attachment.get_str("status").unwrap(), "queued");

    assert_eq!(fixture.reconcile_connections().await, 1);
    assert_eq!(fixture.wake.try_recv().unwrap(), ready.id);
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert!(fixture.wake.is_empty());
    assert_eq!(fixture.command(ready).await.unwrap(), awaiting_attachment);
    fixture.receiver.lose_next_prompt_reply();
}

#[tokio::test(start_paused = true)]
async fn worker_dispatches_a_configured_first_message_and_retires_lifecycle_work() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("first-message", Vec::new(), Some("Inspect the workspace"))
        .await;
    for _ in 0..6 {
        harness.run(&agent.id, harness.now).await;
    }

    let dispatched = harness.stored(&agent.id).await;
    let first = dispatched.conversation.first_message.as_ref().unwrap();
    assert_eq!(dispatched.status, AgentStatus::Working);
    assert_eq!(dispatched.work.step, AgentWorkStep::None);
    assert_eq!(first.state, FirstMessageDelivery::WriteConfirmed);
    assert_eq!(first.attempt, 1);
    let logs = harness.store.agent_log(&agent.id, 0, 40).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn restart_reattaches_without_overwriting_first_message_work() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message(
            "restart-first-message",
            Vec::new(),
            Some("Inspect after restart"),
        )
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let dispatching = harness.stored(&agent.id).await;
    assert_eq!(dispatching.work.step, AgentWorkStep::DispatchFirstMessage);
    assert_eq!(
        dispatching
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .state,
        FirstMessageDelivery::Queued
    );
    harness.registry.fence(
        &dispatching.id,
        dispatching.conversation.runtime_generation,
        dispatching.work.next_fence - 1,
    );

    assert_eq!(
        harness
            .worker
            .reconcile_connections(harness.now)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        harness.stored(&agent.id).await.work.step,
        AgentWorkStep::DispatchFirstMessage
    );
    harness.run(&agent.id, harness.now).await;

    let recovered = harness.stored(&agent.id).await;
    assert_eq!(recovered.status, AgentStatus::Working);
    assert_eq!(recovered.work.step, AgentWorkStep::None);
    assert_eq!(
        recovered.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::WriteConfirmed
    );
    assert_eq!(
        harness
            .store
            .agent_log(&agent.id, 0, 40)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn worker_completes_an_unconfigured_dispatch_step_without_runtime_input() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness.admit("unconfigured-dispatch", Vec::new()).await;
    let mut ready = harness.drive_ready(&agent.id).await;
    let expected = ready.revision;
    ready
        .work
        .schedule(AgentWorkStep::DispatchFirstMessage, rfc3339_at(harness.now));
    ready.revision += 1;
    harness.store.save_agent(expected, ready).await.unwrap();

    harness.run(&agent.id, harness.now).await;
    let completed = harness.stored(&agent.id).await;
    assert_eq!(completed.status, AgentStatus::Ready);
    assert_eq!(completed.work.step, AgentWorkStep::None);
    assert!(completed.conversation.first_message.is_none());
}

#[tokio::test(start_paused = true)]
async fn worker_retries_only_a_proven_first_message_pre_write_failure() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("retry-first", Vec::new(), Some("Run checks"))
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let dispatching = harness.stored(&agent.id).await;
    assert_eq!(dispatching.work.step, AgentWorkStep::DispatchFirstMessage);

    let refusing = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::PromptNotWritten("retired writer".into()))
    });
    let _updates = harness.replace_input(&dispatching, dispatching.work.next_fence, refusing);
    harness.run(&agent.id, harness.now).await;

    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.status, AgentStatus::Ready);
    assert_eq!(retrying.work.step, AgentWorkStep::DispatchFirstMessage);
    assert_eq!(retrying.work.attempts, 1);
    assert_eq!(
        retrying.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::Queued
    );

    let working = ConversationInputSender::spawn(1, |_| async { Ok(()) });
    let _updates = harness.replace_input(&retrying, retrying.work.next_fence, working);
    let retry_at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&retrying.work.ready_at).unwrap());
    assert!(harness.worker.run_one(&agent.id, retry_at).await.unwrap());
    let accepted = harness.stored(&agent.id).await;
    assert_eq!(accepted.work.step, AgentWorkStep::None);
    assert_eq!(
        accepted.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::WriteConfirmed
    );
}

#[tokio::test(start_paused = true)]
async fn worker_retires_ambiguous_first_message_work_into_explicit_recovery() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("ambiguous-first", Vec::new(), Some("Run migration"))
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let dispatching = harness.stored(&agent.id).await;
    let ambiguous = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::Unavailable(
            "receipt lost after admission".into(),
        ))
    });
    let _updates = harness.replace_input(&dispatching, dispatching.work.next_fence, ambiguous);

    harness.run(&agent.id, harness.now).await;
    let recovery = harness.stored(&agent.id).await;
    assert_eq!(recovery.status, AgentStatus::Working);
    assert_eq!(recovery.work.step, AgentWorkStep::None);
    assert_eq!(
        recovery.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::RecoveryRequired
    );
}

#[tokio::test(start_paused = true)]
async fn worker_does_not_resend_a_first_message_fenced_by_the_same_lease() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("in-progress-first", Vec::new(), Some("Keep running"))
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let stamp = rfc3339_at(harness.now);
    let claimed = harness
        .store
        .claim_agent_work(
            &agent.id,
            "agent-worker",
            stamp.clone(),
            rfc3339_at(harness.now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let expected_last_seq = claimed.conversation.last_seq;
    let mut fenced = claimed.clone();
    let fence_sequence = expected_last_seq + 1;
    let turn_sequence = fence_sequence + 1;
    fenced
        .conversation
        .first_message
        .as_mut()
        .unwrap()
        .fence_dispatch_for(turn_sequence, fence_sequence, fence, stamp.clone())
        .unwrap();
    fenced.conversation.active_turn = Some(turn_sequence);
    fenced
        .transition(AgentStatus::Working, stamp.clone(), None)
        .unwrap();
    let logs = vec![
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::DispatchFenced,
            recovery_generation: 1,
        },
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence,
            origin_key: Some("in-progress-first".into()),
        },
        AgentLogKind::OwnerMessage {
            content: "Keep running".into(),
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Working,
        },
    ];
    fenced.conversation.last_seq += u64::try_from(logs.len()).unwrap();
    let parent = layer2_core::sandbox::store::SandboxStore::get_sandbox(
        harness.store.as_ref(),
        &claimed.sandbox_id,
    )
    .await
    .unwrap()
    .unwrap();
    harness
        .store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(layer2_core::sandbox::store::SandboxMutationGuard::capture(
                &parent,
            )),
            expected_agent_revision: claimed.revision,
            expected_last_seq,
            runtime_generation: claimed.conversation.runtime_generation.unwrap(),
            agent: fenced.clone(),
            appended_at: stamp,
            agent_logs: logs,
        })
        .await
        .unwrap();

    harness
        .worker
        .dispatch_first_message(claimed, harness.now)
        .await
        .unwrap();
    assert_eq!(harness.stored(&agent.id).await, fenced);
}
