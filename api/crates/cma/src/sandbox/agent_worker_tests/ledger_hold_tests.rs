use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::AgentStopRequest;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{AgentSlot, ConversationChannel, RuntimeAdoptionRequest, RuntimeObservation};

mod skills;
mod slow;

use layer3_adapter::wire::v4::{
    OpenAgentCompleteRequest, OpenAgentSignInNotice, ReadOpenAgentNoticeReceipt,
    ReadOpenAgentNoticeRequest, ReadOpenAgentNoticeResponse,
};

pub(super) fn due(agent: &Agent) -> SystemTime {
    mongodb::bson::DateTime::parse_rfc3339_str(&agent.work.ready_at)
        .unwrap()
        .to_system_time()
}

pub(super) async fn prepare_control(
    fixture: &ScopedDeleteFixture,
    key: &str,
    operation: MajorOpKind,
) -> (Agent, ActiveOpLease) {
    let h = &fixture.harness;
    let admitted = h.admit(key, Vec::new()).await;
    let current = match operation {
        MajorOpKind::StartAgent => admitted,
        MajorOpKind::StopAgent | MajorOpKind::DeleteAgent => {
            let candidate = fixture.candidate(&admitted.id).await;
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
            let ready = h.stored(&admitted.id).await;
            assert_eq!(ready.status, AgentStatus::Ready);
            let stopping = h
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&ready),
                    reason: AgentStopReason::Owner,
                    requested_at: layer2_core::now_rfc3339(),
                })
                .await
                .unwrap()
                .into_agent();
            if operation == MajorOpKind::StopAgent {
                stopping
            } else {
                let candidate = fixture.candidate(&admitted.id).await;
                assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
                let stopped = h.stored(&admitted.id).await;
                assert_eq!(stopped.status, AgentStatus::Stopped);
                h.store
                    .schedule_agent_delete(AgentDeleteRequest {
                        target: AgentControlTarget::from(&stopped),
                        requested_at: layer2_core::now_rfc3339(),
                    })
                    .await
                    .unwrap()
                    .into_agent()
            }
        }
        _ => panic!("unsupported fixture operation {operation:?}"),
    };
    let lease = fixture.lease(&current.id).await;
    assert_eq!(lease.op_kind, operation);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    (current, lease)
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
    PauseAttach {
        after_attach: bool,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    },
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
    delayed_mutation_refused_at_ms: Mutex<Option<i64>>,
    calls: Mutex<Vec<ReceiverCall>>,
    attached_settings: Mutex<Vec<layer3_adapter::RetainedAgentSettings>>,
    retained_choice_reply: Mutex<Option<layer3_adapter::RetainedChoiceRestore>>,
    mutations: Mutex<Vec<HostedMutation>>,
    sign_in: std::sync::OnceLock<BlockedOpen>,
}

impl ReceiverBackend {
    fn new(backend: InMemoryHostedBackend) -> Self {
        Self {
            backend,
            replies: Mutex::default(),
            delayed_mutation_refused_at_ms: Mutex::default(),
            calls: Mutex::default(),
            attached_settings: Mutex::default(),
            retained_choice_reply: Mutex::default(),
            mutations: Mutex::default(),
            sign_in: std::sync::OnceLock::new(),
        }
    }

    pub(super) fn require_sign_in(
        &self,
        notice: OpenAgentSignInNotice,
        lose_notice_reply: bool,
        visible: Arc<std::sync::atomic::AtomicBool>,
    ) -> Arc<tokio::sync::Notify> {
        let release = Arc::new(tokio::sync::Notify::new());
        assert!(self
            .sign_in
            .set(BlockedOpen {
                notice,
                visible,
                request: Mutex::default(),
                lose_notice_reply: lose_notice_reply.into(),
                release: release.clone(),
            })
            .is_ok());
        release
    }

    pub(super) fn refuse(&self, effect: ReceiverEffect, error: AdapterError) {
        self.refuse_after(effect, error, Duration::ZERO);
    }

    pub(super) fn refuse_after(
        &self,
        effect: ReceiverEffect,
        error: AdapterError,
        delay: Duration,
    ) {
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

    pub(super) fn pause_attach(&self) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        self.pause_attach_at(false)
    }

    pub(super) fn pause_attach_reply(
        &self,
    ) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        self.pause_attach_at(true)
    }

    fn pause_attach_at(
        &self,
        after_attach: bool,
    ) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        self.replies.lock().unwrap().push_back((
            ReceiverEffect::Attach,
            Reply::PauseAttach {
                after_attach,
                entered: entered.clone(),
                release: release.clone(),
            },
        ));
        (entered, release)
    }

    pub(super) fn track_retained_choices(&self) {
        self.reply_to_retained_choices(layer3_adapter::RetainedChoiceRestore::Applied);
    }

    pub(super) fn reply_to_retained_choices(&self, reply: layer3_adapter::RetainedChoiceRestore) {
        self.attached_settings.lock().unwrap().clear();
        *self.retained_choice_reply.lock().unwrap() = Some(reply);
    }

    pub(super) fn attached_settings(&self) -> Vec<layer3_adapter::RetainedAgentSettings> {
        self.attached_settings.lock().unwrap().clone()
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

struct BlockedOpen {
    notice: OpenAgentSignInNotice,
    visible: Arc<std::sync::atomic::AtomicBool>,
    request: Mutex<Option<OpenAgentCompleteRequest>>,
    lose_notice_reply: std::sync::atomic::AtomicBool,
    release: Arc<tokio::sync::Notify>,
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
                *self.delayed_mutation_refused_at_ms.lock().unwrap() =
                    Some(mongodb::bson::DateTime::now().timestamp_millis());
            }
            return Err(error);
        }
        if let (Some(sign_in), HostedMutation::OpenComplete(open)) = (self.sign_in.get(), request) {
            *sign_in.request.lock().unwrap() = Some(open.clone());
            sign_in.release.notified().await;
            sign_in.request.lock().unwrap().take();
        }
        let receipt = self.backend.exchange_mutation(handle, request).await?;
        if matches!(reply, Some(Reply::Lost)) {
            return Err(AdapterError::Unavailable(
                "receiver reply lost after effect".into(),
            ));
        }
        Ok(receipt)
    }

    async fn read_open_agent_notice(
        &self,
        _: &RuntimeHandle,
        request: &ReadOpenAgentNoticeRequest,
    ) -> layer3_adapter::Result<ReadOpenAgentNoticeResponse> {
        let notice = self.sign_in.get().and_then(|blocked| {
            let opening = blocked.request.lock().unwrap();
            let open = opening.as_ref()?;
            (blocked.visible.load(Ordering::Acquire)
                && request.authority_fence == open.authority_fence
                && request.provenance == open.provenance
                && request.request.slot == open.request.resources.agent_id
                && request.request.rt_op_id == open.request.rt_op_id)
                .then(|| blocked.notice.clone())
        });
        if notice.is_some()
            && self
                .sign_in
                .get()
                .is_some_and(|blocked| blocked.lose_notice_reply.swap(false, Ordering::SeqCst))
        {
            return Err(AdapterError::Unavailable(
                "receiver notice reply lost".into(),
            ));
        }
        Ok(layer3_adapter::wire::FencedReceipt::new(
            request.authority_fence,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                notice,
            },
        ))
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
        let pause_reply = match reply {
            Some(Reply::Refuse { error, delay }) => {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                return Err(error);
            }
            Some(Reply::PauseAttach {
                after_attach: false,
                entered,
                release,
            }) => {
                entered.notify_one();
                release.notified().await;
                None
            }
            Some(Reply::PauseAttach {
                after_attach: true,
                entered,
                release,
            }) => Some((entered, release)),
            _ => None,
        };
        let restore = *self.retained_choice_reply.lock().unwrap();
        let requested_choices = settings
            .retained_settings
            .as_ref()
            .is_some_and(|choices| choices.reopened_before_attach && choices.model.is_some());
        if let Some(choices) = settings.retained_settings.as_ref() {
            self.attached_settings.lock().unwrap().push(choices.clone());
        }
        let mut channel = self
            .backend
            .attach_agent(handle, slot, fence, conversation_id, cwd, settings, updates)
            .await?;
        if let Some(outcome) = restore.filter(|_| requested_choices) {
            channel.input = channel.input.with_fixture_restored_choices(outcome);
        }
        if let Some((entered, release)) = pause_reply {
            entered.notify_one();
            release.notified().await;
        }
        Ok(channel)
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

pub(super) async fn receiver_adapter<S: FixtureStore>(
    harness: &Harness<S>,
    receiver: Arc<dyn HostedBackend>,
) -> Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> {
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

pub(super) async fn scoped_receiver() -> (ScopedDeleteFixture, Arc<ReceiverBackend>) {
    scoped_receiver_with_home(false).await
}

pub(super) async fn scoped_receiver_with_home(
    native_pool_home: bool,
) -> (ScopedDeleteFixture, Arc<ReceiverBackend>) {
    let captured = Arc::new(std::sync::OnceLock::new());
    let fixture = ScopedDeleteFixture::with_runtime_home(
        Some(Box::new({
            let captured = captured.clone();
            move |backend| {
                let receiver = Arc::new(ReceiverBackend::new(backend));
                assert!(captured.set(receiver.clone()).is_ok());
                receiver
            }
        })),
        native_pool_home,
    )
    .await;
    (
        fixture,
        captured.get().expect("scoped receiver installed").clone(),
    )
}

pub(super) async fn expire_custody_for_takeover(
    fixture: &ScopedDeleteFixture,
    agent: &Agent,
    lease: &ActiveOpLease,
) {
    let expired = mongodb::bson::DateTime::now().timestamp_millis() - 1;
    let result = fixture
        .database
        .collection::<mongodb::bson::Document>("agents")
        .update_one(
            mongodb::bson::doc! {
                "_id": agent.id.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
                "op_lease.lease_until_ms": lease.lease_until_ms,
            },
            mongodb::bson::doc! {"$set": {"op_lease.lease_until_ms": expired}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}
