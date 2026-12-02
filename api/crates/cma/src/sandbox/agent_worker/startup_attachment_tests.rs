use super::*;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use crate::sandbox::agent_skills::EmptyAgentSkillResolver;
use crate::sandbox::agent_worker::{AgentWorkerConfig, AgentWorkerDependencies};
use crate::sandbox::live_agents::LiveAgentRegistry;
use layer2_core::profiles::{PermissionLevel, ThinkingEffort};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    AgentConversationMutation, AgentConversationStore, AgentLogStore, AgentMessageCheckpoint,
    AgentMessageSnapshot, AgentStore, Page, PageRequest, SandboxCheckpointMutation,
    SandboxLifecycleExecutionStore, SandboxLifecycleMutation, SandboxStore, WorkspaceStore,
    WorktreeStore,
};
use layer2_core::sandbox::{
    AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationIntent,
    AgentOperationRecord, AgentOperationService, AgentSettings, AgentStatus, AgentUpdateOutcome,
    AgentWorkLease, AgentWorkReceipt, DurableAgentUpdateRecorder, InMemorySandboxStore, Sandbox,
};
use layer2_core::{AgentId, SandboxId, SubjectId};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::{HostedAgentOpenSettings, HostedBackend, InMemoryHostedBackend};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{
    AgentOpenReceipt, FencedReceipt, FencedRequest, RequestFrame, ResponseFrame,
};
use layer3_adapter::{
    AgentLaunch, AvailableCommand, AvailableCommandsUpdate, ConversationInput,
    ConversationInputSender, ConversationUpdate, RuntimeHandle, RuntimeObservation,
    RuntimeProvisionRequest, SandboxAdapter as _, SessionUpdate,
};

const OPEN_TIMEOUT: Duration = Duration::from_secs(2);
const HOLDER: &str = "agent-worker";
const CONVERSATION_ID: &str = "conv-non-quiet-reattach";

type StoreRes<T> = Result<T, SandboxStoreError>;
type AdapterRes<T> = layer3_adapter::Result<T>;

struct ReattachBackend {
    inner: InMemoryHostedBackend,
    stall_input_send: bool,
    startup_update: Mutex<Option<ConversationUpdate>>,
    sent: Arc<Mutex<Vec<ConversationInput>>>,
    update_senders: Mutex<Vec<mpsc::Sender<ConversationUpdate>>>,
}

#[async_trait::async_trait]
impl HostedBackend for ReattachBackend {
    async fn provision(&self, req: ProviderSandboxRequest) -> AdapterRes<RuntimeHandle> {
        self.inner.provision(req).await
    }
    async fn adopt(
        &self,
        h: &RuntimeHandle,
        req: &ProviderSandboxRequest,
    ) -> AdapterRes<Option<RuntimeObservation>> {
        self.inner.adopt(h, req).await
    }
    async fn exchange(&self, h: &RuntimeHandle, req: RequestFrame) -> AdapterRes<ResponseFrame> {
        self.inner.exchange(h, req).await
    }
    async fn open_agent(
        &self,
        _handle: &RuntimeHandle,
        launch: FencedRequest<AgentLaunch>,
        resume_conversation: Option<String>,
        _settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> AdapterRes<(ConversationChannel, FencedReceipt<AgentOpenReceipt>)> {
        let update = self.startup_update.lock().unwrap().take();
        if let Some(update) = update {
            updates.send(update).await.unwrap();
        }
        self.update_senders.lock().unwrap().push(updates);
        let sent = self.sent.clone();
        let stall = self.stall_input_send;
        let input = ConversationInputSender::spawn(4, move |item| {
            sent.lock().unwrap().push(item);
            async move {
                if stall {
                    std::future::pending::<()>().await;
                }
                Ok(())
            }
        });
        let conversation_id = resume_conversation.or_else(|| Some(CONVERSATION_ID.into()));
        let receipt = FencedReceipt::new(
            launch.authority_fence,
            AgentOpenReceipt {
                operation_id: launch.request.operation_id,
                request_sha256: launch.request.request_sha256,
                agent_id: launch.request.agent_id,
                cwd: launch.request.cwd,
                home: launch.request.home,
                conversation_id: conversation_id.clone(),
            },
        );
        Ok((
            ConversationChannel {
                input,
                conversation_id,
            },
            receipt,
        ))
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> AdapterRes<()> {
        self.inner.teardown(handle).await
    }
}

struct StallingOperationStore {
    inner: Arc<InMemorySandboxStore>,
    stall_commit: AtomicBool,
    commit_entered: AtomicUsize,
}

#[async_trait::async_trait]
impl AgentStore for StallingOperationStore {
    async fn create_agent(&self, _: Agent) -> StoreRes<()> {
        unreachable!()
    }
    async fn get_agent(&self, id: &AgentId) -> StoreRes<Option<Agent>> {
        self.inner.get_agent(id).await
    }
    async fn save_agent(&self, _: u64, _: Agent) -> StoreRes<()> {
        unreachable!()
    }
    async fn list_agents(&self, _: &SubjectId, _: &PageRequest) -> StoreRes<Page<Agent>> {
        unreachable!()
    }
}

#[async_trait::async_trait]
impl AgentLogStore for StallingOperationStore {
    async fn append_agent_log(
        &self,
        _: &AgentId,
        _: String,
        _: AgentLogKind,
    ) -> StoreRes<AgentLogEntry> {
        unreachable!()
    }
    async fn agent_log(&self, _: &AgentId, _: u64, _: u16) -> StoreRes<Vec<AgentLogEntry>> {
        unreachable!()
    }
}

#[async_trait::async_trait]
impl AgentConversationStore for StallingOperationStore {
    async fn agent_message_snapshot(&self, _: &AgentId) -> StoreRes<Option<AgentMessageSnapshot>> {
        unreachable!()
    }
    async fn agent_message_checkpoint(
        &self,
        _: &AgentId,
    ) -> StoreRes<Option<AgentMessageCheckpoint>> {
        unreachable!()
    }
    async fn commit_agent_message_update(
        &self,
        _: Agent,
        _: Option<AgentMessageCheckpoint>,
        _: AgentMessageCheckpoint,
        _: Option<AgentConversationMutation>,
    ) -> StoreRes<AgentUpdateOutcome> {
        unreachable!()
    }
    async fn commit_agent_conversation(
        &self,
        mutation: AgentConversationMutation,
    ) -> StoreRes<Vec<AgentLogEntry>> {
        self.commit_entered.fetch_add(1, Ordering::SeqCst);
        if self.stall_commit.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.inner.commit_agent_conversation(mutation).await
    }
    async fn pending_agent_approvals(&self, _: &AgentId) -> StoreRes<Vec<AgentLogEntry>> {
        unreachable!()
    }
}

#[async_trait::async_trait]
impl SandboxStore for StallingOperationStore {
    async fn create_sandbox(&self, _: Sandbox) -> StoreRes<()> {
        unreachable!()
    }
    async fn get_sandbox(&self, _: &SandboxId) -> StoreRes<Option<Sandbox>> {
        unreachable!()
    }
    async fn save_sandbox(&self, _: u64, _: Sandbox) -> StoreRes<()> {
        unreachable!()
    }
    async fn list_sandboxes(&self, _: &SubjectId, _: &PageRequest) -> StoreRes<Page<Sandbox>> {
        unreachable!()
    }
}

#[async_trait::async_trait]
impl SandboxLifecycleExecutionStore for StallingOperationStore {
    async fn sandbox_agents(&self, _: &SandboxId, _: &PageRequest) -> StoreRes<Page<Agent>> {
        unreachable!()
    }
    async fn publish_sandbox_checkpoint(&self, _: SandboxCheckpointMutation) -> StoreRes<()> {
        unreachable!()
    }
    async fn commit_sandbox_lifecycle(&self, _: SandboxLifecycleMutation) -> StoreRes<()> {
        unreachable!()
    }
}

enum PendingReplay {
    Settings,
    ManagedContext,
}

struct Fixture {
    store: Arc<InMemorySandboxStore>,
    op_store: Arc<StallingOperationStore>,
    registry: Arc<LiveAgentRegistry>,
    worker: Arc<AgentWorker>,
    backend: Arc<ReattachBackend>,
    agent: Agent,
    context: AgentContext,
    target: LiveAgentTarget,
    now: SystemTime,
}

fn desired_settings() -> AgentSettings {
    AgentSettings {
        model: "gpt-reattach".into(),
        reasoning_effort: ThinkingEffort::XHigh,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    }
}

async fn fixture(
    replay: PendingReplay,
    stall_input_send: bool,
    stall_confirm: bool,
    startup_update: Option<ConversationUpdate>,
) -> Fixture {
    let now = SystemTime::now();
    let stamp = rfc3339_at(now);
    let (mut agent, mut sandbox, mut workspace, mut worktree) =
        crate::sandbox::agent_worker_tests::context_overlap_fixture::parents().await;
    sandbox.revision = 1;
    workspace.revision = 1;
    worktree.revision = 1;
    agent.revision = 1;
    let store = Arc::new(InMemorySandboxStore::default());
    let op_store = Arc::new(StallingOperationStore {
        inner: store.clone(),
        stall_commit: AtomicBool::new(stall_confirm),
        commit_entered: AtomicUsize::new(0),
    });
    let backend = Arc::new(ReattachBackend {
        inner: InMemoryHostedBackend::default(),
        stall_input_send,
        startup_update: Mutex::new(startup_update),
        sent: Arc::new(Mutex::new(Vec::new())),
        update_senders: Mutex::new(Vec::new()),
    });
    let adapter = Arc::new(CodexAdapter::new(
        backend.clone(),
        CodexSandboxSpec::default(),
    ));
    let spec =
        crate::sandbox::runtime_mapping::sandbox_spec(&sandbox, "reattach-timeout-test").unwrap();
    let runtime = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec))
        .await
        .unwrap();
    sandbox.runtime.as_mut().unwrap().runtime_id = runtime.0.clone();

    let open = AgentOpenRequest::new(
        format!("agent:{}:open:v1", agent.id),
        runtime_options(&agent, &sandbox, &worktree),
        None,
    );
    agent.status = AgentStatus::Starting;
    agent.work.step = AgentWorkStep::PublishReady;
    agent.work.lease = Some(AgentWorkLease {
        holder: HOLDER.into(),
        fence: 1,
        expires_at: rfc3339_at(now + Duration::from_secs(60)),
    });
    agent.work.next_fence = 2;
    agent.work.receipts.push(AgentWorkReceipt {
        step: AgentWorkStep::OpenConversation,
        operation_id: open.operation_id,
        request_sha256: open.request_sha256,
        completed_at: stamp.clone(),
    });
    agent.conversation.conversation_id = Some(CONVERSATION_ID.into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.active_turn = None;
    agent.conversation.last_seq = 1;
    let settings = desired_settings();
    agent.conversation.settings = Some(settings.clone());
    let intent = match replay {
        PendingReplay::Settings => AgentOperationIntent::UpdateSettings {
            settings,
            previous: None,
        },
        PendingReplay::ManagedContext => AgentOperationIntent::RefreshContext {
            service_origin: None,
            revision: 2,
            readiness_receipt: "a".repeat(64),
            guidance: "Follow managed rules.".into(),
            previous_guidance: Vec::new(),
            settings,
            working_directory: None,
        },
    };
    agent.conversation.operation =
        Some(AgentOperationRecord::new(1, 1, 1, intent, stamp.clone()).unwrap());
    agent.updated_at = stamp.clone();

    store.create_sandbox(sandbox.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    store.create_worktree(worktree.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    store
        .append_agent_log(
            &agent.id,
            stamp,
            AgentLogKind::WorkStepCompleted {
                step: AgentWorkStep::OpenConversation,
            },
        )
        .await
        .unwrap();

    let registry = Arc::new(LiveAgentRegistry::default());
    let mut config = AgentWorkerConfig::new(HOLDER, "reattach-timeout-test");
    config.open_timeout = OPEN_TIMEOUT;
    config.lease_duration = Duration::from_secs(60);
    config.retry_delay = Duration::from_secs(1);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter,
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(op_store.clone(), registry.clone()),
        },
        config,
    );
    Fixture {
        store,
        op_store,
        registry,
        worker,
        backend,
        target: LiveAgentTarget {
            agent_id: agent.id.clone(),
            conversation_id: CONVERSATION_ID.into(),
            runtime_generation: 1,
        },
        agent,
        context: AgentContext {
            sandbox,
            workspace,
            worktree,
            runtime,
            agent_resource_preparation: false,
        },
        now,
    }
}

impl Fixture {
    async fn reattach(&self) -> Result<LiveAgentAttachment, WorkerFailure> {
        self.worker
            .reattach(&self.agent, &self.context, &self.target)
            .await
    }
    async fn stored(&self) -> Agent {
        self.store.get_agent(&self.agent.id).await.unwrap().unwrap()
    }
    async fn has_commands_log(&self) -> bool {
        self.store
            .agent_log(&self.agent.id, 0, 20)
            .await
            .unwrap()
            .iter()
            .any(|entry| matches!(entry.kind, AgentLogKind::AvailableCommandsSet { .. }))
    }
}

#[tokio::test(start_paused = true)]
async fn startup_attachment_non_quiet_reattach_times_out_when_settings_send_stalls() {
    let f = fixture(PendingReplay::Settings, true, false, None).await;
    let started = tokio::time::Instant::now();
    let failure = f.reattach().await.unwrap_err();
    assert_eq!(started.elapsed(), OPEN_TIMEOUT);
    assert_eq!(failure.class(), "agent_conversation_open_timeout");
    assert!(failure.is_retryable());
    assert!(matches!(
        f.backend.sent.lock().unwrap().as_slice(),
        [ConversationInput::Configure { model, .. }] if model == "gpt-reattach"
    ));
    assert!(!f.registry.target_is_staged(&f.target));
    assert!(!f.registry.published_target_is_attached(&f.target));
}

#[tokio::test(start_paused = true)]
async fn startup_attachment_non_quiet_reattach_times_out_when_confirmation_stalls() {
    for replay in [PendingReplay::Settings, PendingReplay::ManagedContext] {
        let f = fixture(replay, false, true, None).await;
        let started = tokio::time::Instant::now();
        let failure = f.reattach().await.unwrap_err();
        assert_eq!(started.elapsed(), OPEN_TIMEOUT);
        assert_eq!(failure.class(), "agent_conversation_open_timeout");
        assert!(failure.is_retryable());
        assert_eq!(f.op_store.commit_entered.load(Ordering::SeqCst), 1);
        assert!(!f.registry.target_is_staged(&f.target));
    }
}

#[tokio::test(start_paused = true)]
async fn startup_attachment_non_quiet_reattach_replays_settings_and_preserves_buffered_updates() {
    let startup_update = ConversationUpdate::Said(SessionUpdate::AvailableCommandsUpdate(
        AvailableCommandsUpdate::new(vec![AvailableCommand::new("lint", "Run lint checks")]),
    ));
    let f = fixture(PendingReplay::Settings, false, false, Some(startup_update)).await;
    let attachment = f.reattach().await.unwrap();
    assert!(f.registry.target_is_staged(&f.target));
    assert!(matches!(
        f.backend.sent.lock().unwrap().as_slice(),
        [ConversationInput::Configure { model, .. }] if model == "gpt-reattach"
    ));
    let stored = f.stored().await;
    assert_eq!(stored.status, AgentStatus::Starting);
    assert!(!stored.settings_pending());
    assert!(!f.has_commands_log().await);

    f.registry.publish_and_activate(&attachment).unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while !f.has_commands_log().await {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("buffered startup update must be delivered after activation");
}

#[tokio::test(start_paused = true)]
async fn startup_attachment_non_quiet_reattach_replays_managed_context_and_attaches() {
    let f = fixture(PendingReplay::ManagedContext, false, false, None).await;
    let _attachment = f.reattach().await.unwrap();
    assert!(f.registry.target_is_staged(&f.target));
    assert!(matches!(
        f.backend.sent.lock().unwrap().as_slice(),
        [ConversationInput::RefreshContext { .. }]
    ));
    let stored = f.stored().await;
    assert_eq!(stored.conversation.managed_guidance_revision, 2);
    assert!(stored.pending_managed_context().is_none());
    assert_eq!(
        stored.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::ExecutionObserved
    );
}

#[tokio::test(start_paused = true)]
async fn startup_attachment_publish_ready_retries_on_non_quiet_reattach_timeout() {
    let f = fixture(PendingReplay::Settings, false, true, None).await;
    let started = tokio::time::Instant::now();
    f.worker
        .publish_ready(f.agent.clone(), f.now)
        .await
        .unwrap();
    assert_eq!(started.elapsed(), OPEN_TIMEOUT);
    let stored = f.stored().await;
    assert_eq!(stored.status, AgentStatus::Starting);
    assert_eq!(stored.work.step, AgentWorkStep::PublishReady);
    assert!(stored.work.lease.is_none());
    assert_eq!(stored.work.attempts, 1);
    let logs = f.store.agent_log(&f.agent.id, 0, 20).await.unwrap();
    assert!(logs.iter().any(|entry| matches!(
        &entry.kind,
        AgentLogKind::WorkStepFailed {
            step: AgentWorkStep::PublishReady,
            failure,
        } if failure.class == "agent_conversation_open_timeout"
    )));
}
