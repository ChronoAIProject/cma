use super::*;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, AgentStopRequest};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{AgentSlot, ConversationChannel, RuntimeAdoptionRequest, RuntimeObservation};

mod skills;
mod slow;

pub(super) const CASES: [(AgentWorkStep, ReceiverEffect, AgentWorkStep); 10] = [
    (
        AgentWorkStep::AddWorktree,
        ReceiverEffect::Open,
        AgentWorkStep::MaterializeHome,
    ),
    (
        AgentWorkStep::MaterializeHome,
        ReceiverEffect::Open,
        AgentWorkStep::OpenConversation,
    ),
    (
        AgentWorkStep::OpenConversation,
        ReceiverEffect::Open,
        AgentWorkStep::PublishReady,
    ),
    (
        AgentWorkStep::PublishReady,
        ReceiverEffect::Attach,
        AgentWorkStep::PublishConnection,
    ),
    (
        AgentWorkStep::DispatchFirstMessage,
        ReceiverEffect::Attach,
        AgentWorkStep::None,
    ),
    (
        AgentWorkStep::PublishConnection,
        ReceiverEffect::Attach,
        AgentWorkStep::None,
    ),
    (
        AgentWorkStep::CloseProcess,
        ReceiverEffect::Stop,
        AgentWorkStep::PublishStopped,
    ),
    (
        AgentWorkStep::EnsureProcessClosed,
        ReceiverEffect::Stop,
        AgentWorkStep::RemoveHome,
    ),
    (
        AgentWorkStep::RemoveHome,
        ReceiverEffect::Purge,
        AgentWorkStep::RemoveWorktree,
    ),
    (
        AgentWorkStep::RemoveWorktree,
        ReceiverEffect::Purge,
        AgentWorkStep::PublishDeleted,
    ),
];

pub(super) fn due(agent: &Agent) -> SystemTime {
    SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&agent.work.ready_at).unwrap())
}

pub(super) fn worker<S: FixtureStore>(
    h: &Harness<S>,
    store: Arc<S>,
    holder: &str,
) -> Arc<AgentWorker> {
    worker_with_adapter(h, store, holder, h.adapter.clone())
}

fn worker_with_adapter<S: FixtureStore>(
    h: &Harness<S>,
    store: Arc<S>,
    holder: &str,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
) -> Arc<AgentWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter,
            skills: Arc::new(EmptyAgentSkillResolver),
            // A restarted API must recover without a local staged attachment.
            registry: registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(store, registry),
        },
        AgentWorkerConfig::new(holder, DEPLOYMENT_ID),
    )
}

pub(super) async fn prepare<S: FixtureStore>(h: &Harness<S>, step: AgentWorkStep) -> Agent {
    let agent = h
        .admit_with_first_message("ledger-hold", vec![], Some("synthetic input"))
        .await;
    let startup = match step {
        AgentWorkStep::AddWorktree => Some(0),
        AgentWorkStep::MaterializeHome => Some(1),
        AgentWorkStep::OpenConversation => Some(2),
        AgentWorkStep::PublishReady => Some(3),
        AgentWorkStep::DispatchFirstMessage => Some(5),
        _ => None,
    };
    if let Some(count) = startup {
        for _ in 0..count {
            run_preparation(h, &agent.id).await;
        }
        return h.stored(&agent.id).await;
    }
    if step == AgentWorkStep::EnsureProcessClosed {
        for _ in 0..2 {
            run_preparation(h, &agent.id).await;
        }
        let receiver = Arc::new(ReceiverBackend::new(h.backend.clone()));
        let adapter = receiver_adapter(h, receiver.clone()).await;
        let worker = worker_with_adapter(h, h.store.clone(), "cleanup-preparation", adapter);
        receiver.lose_reply(ReceiverEffect::Open);
        let at = due(&h.stored(&agent.id).await)
            .max(h.now)
            .max(SystemTime::now());
        assert!(worker.run_one(&agent.id, at).await.unwrap());
        let at = due(&h.stored(&agent.id).await).max(at);
        receiver.refuse(
            ReceiverEffect::Open,
            AdapterError::Rejected("synthetic rejection".into()),
        );
        assert!(worker.run_one(&agent.id, at).await.unwrap());
        let failed = h.stored(&agent.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        h.store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&failed),
                requested_at: rfc3339_at(at),
            })
            .await
            .unwrap();
        return h.stored(&agent.id).await;
    }
    for _ in 0..6 {
        run_preparation(h, &agent.id).await;
    }
    let ready = h.stored(&agent.id).await;
    assert!(ready.conversation.active_turn.is_some());
    if step == AgentWorkStep::PublishConnection {
        h.store
            .schedule_agent_connection_recovery(
                AgentConnectionRecoveryCandidate::from_agent(&ready)
                    .unwrap()
                    .restart_request(rfc3339_at(SystemTime::now().max(h.now))),
            )
            .await
            .unwrap();
        return h.stored(&agent.id).await;
    }
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(SystemTime::now().max(h.now)),
        })
        .await
        .unwrap();
    run_preparation(h, &agent.id).await;
    if step == AgentWorkStep::CloseProcess {
        return h.stored(&agent.id).await;
    }
    for _ in 0..2 {
        run_preparation(h, &agent.id).await;
    }
    let stopped = h.stored(&agent.id).await;
    h.store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: rfc3339_at(SystemTime::now().max(h.now)),
        })
        .await
        .unwrap();
    run_preparation(h, &agent.id).await;
    if step == AgentWorkStep::RemoveWorktree {
        run_preparation(h, &agent.id).await;
    }
    h.stored(&agent.id).await
}

async fn run_preparation<S: FixtureStore>(h: &Harness<S>, id: &AgentId) {
    let current = h.stored(id).await;
    let at = due(&current).max(h.now).max(SystemTime::now());
    assert!(h
        .worker
        .run_one(id, at)
        .await
        .unwrap_or_else(|error| { panic!("fixture failed at {:?}: {error}", current.work.step) }));
}

pub(super) fn preserved(before: &Agent, after: &Agent) {
    assert_eq!(after.status, before.status);
    assert_eq!(after.work.step, before.work.step);
    assert!(after.work.lease.is_none());
    assert_eq!(after.work.receipts, before.work.receipts);
    assert_eq!(after.work.cleanup_debt, before.work.cleanup_debt);
    assert_eq!(after.work.resolved_skills, before.work.resolved_skills);
    assert_eq!(after.requested_stop_reason, before.requested_stop_reason);
    assert_eq!(after.failure, before.failure);
    assert_eq!(after.stopped_at, before.stopped_at);
    assert_eq!(after.deleted_at, before.deleted_at);
    let mut expected = before.conversation.clone();
    expected.last_seq = after.conversation.last_seq;
    assert_eq!(after.conversation, expected);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReceiverEffect {
    Open,
    Attach,
    Stop,
    Purge,
    InstallSkill,
}

enum Reply {
    Refuse {
        error: AdapterError,
        delay: Duration,
    },
    Lost,
}

#[derive(Clone)]
struct ReceiverCall {
    effect: ReceiverEffect,
    fence: u64,
    operation: String,
    digest: String,
}

pub(super) struct ReceiverBackend {
    backend: InMemoryHostedBackend,
    replies: Mutex<VecDeque<(ReceiverEffect, Reply)>>,
    calls: Mutex<Vec<ReceiverCall>>,
    mutations: Mutex<Vec<HostedMutation>>,
}

impl ReceiverBackend {
    fn new(backend: InMemoryHostedBackend) -> Self {
        Self {
            backend,
            replies: Mutex::default(),
            calls: Mutex::default(),
            mutations: Mutex::default(),
        }
    }

    pub(super) fn refuse(&self, effect: ReceiverEffect, error: AdapterError) {
        self.refuse_after(effect, error, Duration::ZERO);
    }

    fn refuse_after(&self, effect: ReceiverEffect, error: AdapterError, delay: Duration) {
        self.replies
            .lock()
            .unwrap()
            .push_back((effect, Reply::Refuse { error, delay }));
    }

    pub(super) fn lose_reply(&self, effect: ReceiverEffect) {
        self.replies
            .lock()
            .unwrap()
            .push_back((effect, Reply::Lost));
    }

    pub(super) fn count(&self, effect: ReceiverEffect) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.effect == effect)
            .count()
    }

    pub(super) fn mutations(&self) -> Vec<HostedMutation> {
        self.mutations.lock().unwrap().clone()
    }

    fn observe(&self, call: ReceiverCall) -> Option<Reply> {
        let effect = call.effect;
        self.calls.lock().unwrap().push(call);
        let mut replies = self.replies.lock().unwrap();
        let index = replies.iter().position(|(pending, _)| *pending == effect)?;
        replies.remove(index).map(|(_, reply)| reply)
    }
}

fn mutation_call(request: &HostedMutation) -> Option<ReceiverCall> {
    macro_rules! call {
        ($effect:ident, $value:expr) => {
            Some(ReceiverCall {
                effect: ReceiverEffect::$effect,
                fence: $value.authority_fence,
                operation: $value.request.rt_op_id.clone(),
                digest: layer2_core::profiles::content_digest(&$value.request).unwrap(),
            })
        };
    }
    match request {
        HostedMutation::OpenComplete(value) => call!(Open, value),
        HostedMutation::Stop(value) => call!(Stop, value),
        HostedMutation::PurgeSlot(value) => call!(Purge, value),
        HostedMutation::InstallSkill(value) => call!(InstallSkill, value),
        _ => None,
    }
}

pub(super) fn request_identity(request: &HostedMutation) -> (u64, String, String) {
    let call = mutation_call(request).expect("expected an Agent receiver mutation");
    (call.fence, call.operation, call.digest)
}

#[async_trait::async_trait]
impl HostedBackend for ReceiverBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.backend.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.backend.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.backend.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.mutations.lock().unwrap().push(request.clone());
        let reply = mutation_call(request).and_then(|call| self.observe(call));
        if let Some(Reply::Refuse { error, delay }) = reply {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            return Err(error);
        }
        let receipt = self.backend.exchange_mutation(handle, request).await?;
        if matches!(reply, Some(Reply::Lost)) {
            return Err(AdapterError::Unavailable(
                "receiver reply lost after effect".into(),
            ));
        }
        Ok(receipt)
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let reply = self.observe(ReceiverCall {
            effect: ReceiverEffect::Attach,
            fence,
            operation: conversation_id.to_owned(),
            digest: layer2_core::profiles::content_digest(&(slot, cwd)).unwrap(),
        });
        if let Some(Reply::Refuse { error, delay }) = reply {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            return Err(error);
        }
        self.backend
            .attach_agent(handle, slot, fence, conversation_id, cwd, settings, updates)
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

async fn receiver_adapter<S: FixtureStore>(
    harness: &Harness<S>,
    receiver: Arc<ReceiverBackend>,
) -> Arc<dyn SandboxAdapter> {
    let sandbox = harness
        .store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let adapter = skill_home::with_bound_home(
        CodexAdapter::new(receiver, CodexSandboxSpec::default()),
        sandbox
            .lifecycle
            .home
            .as_ref()
            .expect("the receiver fixture requires a retained home"),
    );
    let binding = sandbox.runtime.as_ref().unwrap();
    let request = RuntimeAdoptionRequest::new(
        binding.provision_generation.unwrap(),
        harness.runtime.clone(),
        sandbox_spec(&sandbox),
    )
    .with_expected_image(binding.runtime_version.clone());
    let adopted = adapter.adopt_runtime(&request).await.unwrap().unwrap();
    assert_eq!(adopted.handle, harness.runtime);
    Arc::new(adapter)
}

pub(super) async fn observe_receiver<S: FixtureStore>(h: &mut Harness<S>) -> Arc<ReceiverBackend> {
    let receiver = Arc::new(ReceiverBackend::new(h.backend.clone()));
    let adapter = receiver_adapter(h, receiver.clone()).await;
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    config.lease_duration = Duration::from_secs(30);
    config.retry_delay = Duration::from_secs(1);
    config.open_timeout = Duration::from_secs(2);
    h.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: h.store.clone(),
            adapter: adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        config,
    );
    h.adapter = adapter;
    receiver
}

#[tokio::test(start_paused = true)]
async fn ledger_hold_paths_release_leases_keep_identity_and_advance_only_after_success() {
    for (step, op, next) in CASES {
        let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        h.now = SystemTime::now();
        let initial = prepare(&h, step).await;
        assert_eq!(initial.work.step, step);
        let parent = h.store.get_sandbox(&initial.sandbox_id).await.unwrap();
        let receiver = observe_receiver(&mut h).await;
        let mut previous = initial.clone();
        let mut at = due(&previous).max(h.now);
        for (attempt, delay) in [30, 60, 120, 240, 300, 300].into_iter().enumerate() {
            let worker = worker(&h, h.store.clone(), &format!("holder-{attempt}"));
            receiver.refuse(
                op,
                AdapterError::RuntimeLedgerHold(
                    "runtime mutation ledger capacity is exhausted".into(),
                ),
            );
            assert!(worker.run_one(&initial.id, at).await.unwrap(), "{step:?}");
            let held = h.stored(&initial.id).await;
            // First startup attempt may record its original effect intent.
            if attempt > 0
                || !matches!(
                    step,
                    AgentWorkStep::AddWorktree
                        | AgentWorkStep::MaterializeHome
                        | AgentWorkStep::OpenConversation
                )
            {
                preserved(&previous, &held);
            }
            assert_eq!(held.status, initial.status);
            assert_eq!(held.work.step, step);
            assert_eq!(held.work.attempts, attempt as u32 + 1);
            assert_eq!(
                due(&held)
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    - layer2_core::seconds_from_rfc3339(&held.updated_at).unwrap(),
                delay
            );
            assert!(held.work.lease.is_none());
            assert!(!worker
                .run_one(&initial.id, due(&held) - Duration::from_secs(1))
                .await
                .unwrap());
            assert_eq!(
                h.store.get_sandbox(&initial.sandbox_id).await.unwrap(),
                parent
            );
            at = due(&held);
            previous = held;
        }
        let identities: Vec<_> = receiver
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.effect == op)
            .map(|call| (call.fence, call.operation.clone(), call.digest.clone()))
            .collect();
        assert_eq!(identities.len(), 6, "{step:?}");
        for pair in identities.windows(2) {
            assert!(pair[0].0 < pair[1].0);
            assert_eq!((&pair[0].1, &pair[0].2), (&pair[1].1, &pair[1].2));
        }
        let logs = h
            .store
            .agent_log(&initial.id, initial.conversation.last_seq, 100)
            .await
            .unwrap();
        assert_eq!(logs.iter().filter(|entry| matches!(&entry.kind,
            AgentLogKind::WorkStepFailed { failure, .. } if failure.class == "agent_runtime_ledger_hold")).count(), 1);
        assert!(worker(&h, h.store.clone(), "successful-holder")
            .run_one(&initial.id, at)
            .await
            .unwrap());
        let advanced = h.stored(&initial.id).await;
        assert_eq!(advanced.work.step, next, "{step:?}");
        assert_eq!(advanced.work.attempts, 0);
        assert!(advanced.work.lease.is_none());
    }
}
