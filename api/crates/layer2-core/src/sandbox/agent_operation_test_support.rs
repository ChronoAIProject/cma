use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use layer3_adapter::{
    AdapterError, ContentBlock, ConversationInput, ConversationInputSender, ConversationUpdate,
    PromptResponse, TurnStopReason,
};

use crate::profiles::{AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort};
use crate::sandbox::store::{
    AgentConversationMutation, AgentConversationStore, AgentLogStore, AgentStore, Page,
    PageRequest, SandboxCheckpointMutation, SandboxLifecycleExecutionStore,
    SandboxLifecycleMutation, SandboxStore, SandboxStoreError,
};
use crate::{
    AgentId, AgentProfileId, Authorization, Caller, Capability, RuntimeCapabilities,
    RuntimeCapability, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};

use cma_sandbox_domain::agent_work_authority::AgentWorkAuthority;

use super::*;

pub use super::agent_reads_fold::{fold_agent_log, AgentLogProjection};
pub use super::conversation_fold::{fold_update, ConversationChange, FoldedConversationUpdate};
pub use super::conversation_observation_fold::usage;
pub use super::lifecycle_test_support::{checkpoint, lease, retained_launch_home, sandbox};
pub use super::runtime_recovery_agents::recover_agent;
pub use super::runtime_update_test_support::{image, native};

impl turn_timeout::TurnTimeout {
    /// Construct a timeout through the ordinary admission entry point in fixtures.
    pub fn accept_for_test(
        binding: turn_timeout::TurnTimeoutBinding,
        action_id: String,
        cause: turn_timeout::TurnTimeoutCause,
        waiting_since_ms: i64,
        deadline_at_ms: i64,
    ) -> Result<Self, turn_timeout::TurnTimeoutError> {
        Self::admit(binding, action_id, cause, waiting_since_ms, deadline_at_ms)
    }
}

pub fn validate_skill_installations(
    work: &AgentWorkState,
    profile: &[crate::profiles::SkillRef],
) -> Result<(), SandboxModelError> {
    super::agent_live_skills::validate_installations(work, profile)
}

impl Sandbox {
    pub fn validate_resumed_binding_for_test(
        &self,
        binding: &RuntimeBinding,
    ) -> Result<(), SandboxModelError> {
        self.validate_resumed_binding(binding)
    }
}

impl SandboxLifecycleMetadata {
    pub fn cancel_operation_for_test(&mut self) {
        self.cancel_operation();
    }

    pub fn select_home_recovery_for_test(
        &self,
    ) -> Result<Option<Box<SandboxHomeRecovery>>, SandboxModelError> {
        self.select_home_recovery()
    }
}

impl super::model_credit::AgentTurnFunding {
    pub async fn pending_commands_for_test(
        &self,
        page: &PageRequest,
    ) -> Result<Page<crate::ids::AgentCommandId>, super::model_credit::FundingError> {
        self.pending_commands(page).await
    }
}

pub fn streaming_progress(
    command: &super::agent_io::AdmittedAgentCommand,
    head: &super::agent_io::CommandReconcileHead,
) -> bool {
    command.streaming_progress(head)
}

pub const NOW: &str = "2026-09-05T00:00:00Z";
pub const LATER: &str = "2026-09-05T00:00:01Z";
pub const LATEST: &str = "2026-09-05T00:00:02Z";
pub const ACTIVE_TURN: u64 = 7;
pub const APPROVAL_ID: &str = "approval-one";
pub const APPROVAL_LOCATOR: &str = "opaque/runtime/locator";
pub const WORKER: &str = "worker-one";

pub const ALL_AGENT_STATUSES: [AgentStatus; 8] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopped,
    AgentStatus::Deleted,
    AgentStatus::Failed,
];

pub fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

pub fn unauthorized_owner() -> Caller {
    Caller::new(SubjectId::new("owner"), Authorization::none())
}

pub fn other_owner() -> Caller {
    Caller::new(
        SubjectId::new("other"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

pub fn test_agent(status: AgentStatus, first_message: Option<&str>) -> Agent {
    Agent {
        id: AgentId("agt_operations".into()),
        worktree_id: WorktreeId("wkt_operations".into()),
        workspace_id: WorkspaceId("wks_operations".into()),
        sandbox_id: SandboxId("sbx_operations".into()),
        owner: SubjectId::new("owner"),
        creation_key: "manual:operations".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_operations".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        },
        capabilities: full_capabilities(),
        status,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("conversation-operations".into()),
            runtime_generation: Some(3),
            last_seq: 0,
            first_message: first_message.map(|text| {
                FirstMessageRecord::new("origin-one", text, NOW).expect("valid first message")
            }),
            active_turn: matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval)
                .then_some(ACTIVE_TURN),
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: Some(NOW.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

pub async fn seed_active_parent(store: &InMemorySandboxStore) -> Sandbox {
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    sandbox.id = SandboxId("sbx_operations".into());
    sandbox.lifecycle.home = Some(Box::new(
        crate::sandbox::lifecycle_test_support::retained_launch_home(&sandbox.id),
    ));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    let binding = sandbox.runtime.as_mut().unwrap();
    binding.provision_generation = Some(1);
    binding.boot_id = Some("a".repeat(32));
    sandbox.revision = 1;
    store.create_sandbox(sandbox.clone()).await.unwrap();
    sandbox
}

pub fn authorize_first_message_work(agent: &mut Agent, fence: u64) {
    use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let mut lease = ActiveOpLease::successor(
        None,
        format!("first-input:{}", agent.id),
        MajorOpKind::Turn,
        WORKER.into(),
        crate::seconds_from_rfc3339(NOW).unwrap() as i64 * 1000,
    )
    .unwrap();
    lease.op_fence = fence;
    agent.hydrate_operation_lease(Some(lease));
}

pub fn work_authority(fence: u64) -> AgentWorkAuthority {
    AgentWorkAuthority::new(WORKER.into(), fence).unwrap()
}

pub fn operation_record(intent: AgentOperationIntent) -> AgentOperationRecord {
    AgentOperationRecord::new(1, 3, ACTIVE_TURN, intent, NOW.into()).unwrap()
}

pub fn full_capabilities() -> RuntimeCapabilities {
    RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Steer,
        RuntimeCapability::Interrupt,
    ])
}

pub fn prompt_text(content: &[ContentBlock]) -> &str {
    match content {
        [ContentBlock::Text(text)] => &text.text,
        _ => panic!("expected one text block"),
    }
}

pub fn recording_sender(
    result: Result<(), AdapterError>,
) -> (ConversationInputSender, Arc<Mutex<Vec<ConversationInput>>>) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let sender = ConversationInputSender::spawn(4, move |input| {
        captured.lock().unwrap().push(input);
        let result = result.clone();
        async move { result }
    });
    (sender, inputs)
}

pub fn fence_checking_sender(
    store: Arc<InMemorySandboxStore>,
    id: AgentId,
    fence_seen: Arc<AtomicBool>,
    inputs: Arc<Mutex<Vec<ConversationInput>>>,
) -> ConversationInputSender {
    ConversationInputSender::spawn(2, move |input| {
        let store = store.clone();
        let id = id.clone();
        let fence_seen = fence_seen.clone();
        let inputs = inputs.clone();
        async move {
            inputs.lock().unwrap().push(input);
            let agent = store
                .get_agent(&id)
                .await
                .map_err(|error| AdapterError::Rejected(error.to_string()))?
                .ok_or_else(|| AdapterError::Rejected("agent absent".into()))?;
            let fenced =
                agent.status == AgentStatus::Working
                    && agent.conversation.operation.as_ref().is_some_and(|record| {
                        record.state == AgentOperationDelivery::DispatchFenced
                    });
            fence_seen.store(fenced, Ordering::SeqCst);
            fenced
                .then_some(())
                .ok_or_else(|| AdapterError::Rejected("durable fence absent".into()))
        }
    })
}

pub fn completing_sender(
    store: Arc<InMemorySandboxStore>,
    id: AgentId,
    cancelled: bool,
) -> ConversationInputSender {
    let recorder = DurableAgentUpdateRecorder::new(store);
    ConversationInputSender::spawn(2, move |_| {
        let recorder = recorder.clone();
        let id = id.clone();
        async move {
            let reason = if cancelled {
                TurnStopReason::Cancelled
            } else {
                TurnStopReason::EndTurn
            };
            recorder
                .record_update(
                    &id,
                    3,
                    &mut AgentMessageAssembly::default(),
                    &ConversationUpdate::TurnEnded(PromptResponse::new(reason)),
                    LATEST.into(),
                )
                .await
                .map_err(|error| AdapterError::Rejected(error.to_string()))?;
            Ok(())
        }
    })
}

pub async fn seed_waiting_approval(store: &InMemorySandboxStore) -> Agent {
    seed_active_parent(store).await;
    let working = test_agent(AgentStatus::Working, None);
    store.create_agent(working.clone()).await.unwrap();
    let mut waiting = working.clone();
    waiting
        .transition(AgentStatus::WaitingApproval, LATER.into(), None)
        .unwrap();
    waiting.conversation.last_seq = 2;
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: None,
            expected_agent_revision: working.revision,
            expected_last_seq: 0,
            runtime_generation: 3,
            agent: waiting.clone(),
            appended_at: LATER.into(),
            agent_logs: vec![
                AgentLogKind::ApprovalRequested {
                    approval_id: APPROVAL_ID.into(),
                    action: Some("write file".into()),
                    detail: Some("src/lib.rs".into()),
                    runtime_locator: Some(APPROVAL_LOCATOR.into()),
                },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::WaitingApproval,
                },
            ],
        })
        .await
        .unwrap();
    waiting
}

pub struct TestRuntimeRegistry {
    capabilities: RuntimeCapabilities,
    sender: ConversationInputSender,
    resolutions: AtomicUsize,
    fail_on_resolution: Option<usize>,
}

impl TestRuntimeRegistry {
    pub fn new(
        capabilities: RuntimeCapabilities,
        sender: ConversationInputSender,
    ) -> Arc<Self> {
        Arc::new(Self {
            capabilities,
            sender,
            resolutions: AtomicUsize::new(0),
            fail_on_resolution: None,
        })
    }

    pub fn fail_on_resolution(self: Arc<Self>, resolution: usize) -> Arc<Self> {
        Arc::new(Self {
            capabilities: self.capabilities.clone(),
            sender: self.sender.clone(),
            resolutions: AtomicUsize::new(0),
            fail_on_resolution: Some(resolution),
        })
    }

    pub fn resolutions(&self) -> usize {
        self.resolutions.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl AgentRuntimeRegistry for TestRuntimeRegistry {
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        let resolution = self.resolutions.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_on_resolution == Some(resolution) {
            return Err(AgentRuntimeError::Unavailable("registry changed".into()));
        }
        if target.agent_id != AgentId("agt_operations".into())
            || target.conversation_id != "conversation-operations"
            || target.runtime_generation != 3
        {
            return Err(AgentRuntimeError::StaleGeneration);
        }
        Ok(AgentRuntimeConnection {
            capabilities: self.capabilities.clone(),
            input: self.sender.clone(),
        })
    }

    async fn fence(
        &self,
        _agent_id: &AgentId,
        _authority_fence: u64,
    ) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

#[derive(Default)]
pub struct RejectingConversationStore {
    pub inner: InMemorySandboxStore,
    pub hold_commit_reply: Option<tokio::sync::Notify>,
    pub parent_reads: AtomicUsize,
    pub reject_commits: AtomicBool,
    pub conflict_commits: AtomicBool,
    pub commit_attempts: AtomicUsize,
}

#[async_trait]
impl AgentLogStore for RejectingConversationStore {
    async fn append_agent_log(
        &self,
        agent_id: &AgentId,
        appended_at: String,
        kind: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        self.inner
            .append_agent_log(agent_id, appended_at, kind)
            .await
    }

    async fn agent_log(
        &self,
        agent_id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.inner.agent_log(agent_id, after, limit).await
    }
}

#[async_trait]
impl AgentStore for RejectingConversationStore {
    async fn create_agent(&self, agent: Agent) -> Result<(), SandboxStoreError> {
        self.inner.create_agent(agent).await
    }

    async fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        self.inner.get_agent(id).await
    }

    async fn save_agent(
        &self,
        expected_revision: u64,
        agent: Agent,
    ) -> Result<(), SandboxStoreError> {
        self.inner.save_agent(expected_revision, agent).await
    }

    async fn list_agents(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        self.inner.list_agents(owner, page).await
    }
}

#[async_trait]
impl SandboxStore for RejectingConversationStore {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }

    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.parent_reads.fetch_add(1, Ordering::SeqCst);
        self.inner.get_sandbox(id).await
    }

    async fn save_sandbox(
        &self,
        expected_revision: u64,
        sandbox: Sandbox,
    ) -> Result<(), SandboxStoreError> {
        self.inner.save_sandbox(expected_revision, sandbox).await
    }

    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.list_sandboxes(owner, page).await
    }
}

#[async_trait]
impl SandboxLifecycleExecutionStore for RejectingConversationStore {
    async fn sandbox_agents(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        self.inner.sandbox_agents(sandbox_id, page).await
    }

    async fn publish_sandbox_checkpoint(
        &self,
        mutation: SandboxCheckpointMutation,
    ) -> Result<(), SandboxStoreError> {
        self.inner.publish_sandbox_checkpoint(mutation).await
    }

    async fn commit_sandbox_lifecycle(
        &self,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        self.inner.commit_sandbox_lifecycle(mutation).await
    }
}

#[path = "agent_operation_test_support_store.rs"]
mod conversation_store;

#[derive(Clone)]
pub struct StubResources {
    pub response: Arc<Mutex<Result<SandboxResourceReading, SandboxResourceReadError>>>,
    pub seen: Arc<Mutex<Vec<SandboxId>>>,
}

impl StubResources {
    pub fn reporting(reading: SandboxResourceReading) -> Self {
        Self {
            response: Arc::new(Mutex::new(Ok(reading))),
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait]
impl SandboxResourceReader for StubResources {
    async fn sandbox_resources(
        &self,
        sandbox: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        self.seen.lock().unwrap().push(sandbox.id.clone());
        self.response.lock().unwrap().clone()
    }
}

pub fn read_service(store: Arc<InMemorySandboxStore>) -> Arc<AgentReadService> {
    AgentReadService::new(
        store,
        Arc::new(StubResources::reporting(SandboxResourceReading::default())),
    )
}
