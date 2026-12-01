use super::super::super::agent_worker::same_connection_claim;
use super::super::super::live_agents::LiveAgentAttachment;
use super::*;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentConnectionRecoveryOutcome,
    AgentConnectionRecoveryRequest, AgentLogStore, AgentStore, AgentWorkDiscovery,
    AgentWorkMutation, AgentWorkPublicationParents, AgentWorkerStore, Page, PageRequest,
    SandboxStore, SandboxStoreError, WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::{AgentLogEntry, Worktree};
use layer2_core::seconds_from_rfc3339;
use tokio::sync::broadcast;

struct ScriptedCommitStore {
    inner: Arc<InMemorySandboxStore>,
    commit_errors: Mutex<VecDeque<Result<(), SandboxStoreError>>>,
}

impl ScriptedCommitStore {
    fn new(inner: Arc<InMemorySandboxStore>, errors: Vec<Result<(), SandboxStoreError>>) -> Self {
        Self {
            inner,
            commit_errors: Mutex::new(errors.into()),
        }
    }

    fn next_commit_override(&self) -> Option<Result<(), SandboxStoreError>> {
        self.commit_errors.lock().unwrap().pop_front()
    }
}

macro_rules! forward_lifecycle {
    ($trait:ident { $(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)* }) => {
        #[async_trait::async_trait]
        impl $trait for ScriptedCommitStore {
            $(async fn $name(&self, $($arg: $ty),*) -> $ret {
                self.inner.$name($($arg),*).await
            })*
        }
    };
}

forward_lifecycle!(SandboxStore {
    fn create_sandbox(sandbox: Sandbox) -> Result<(), SandboxStoreError>;
    fn get_sandbox(id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError>;
    fn save_sandbox(expected_revision: u64, sandbox: Sandbox) -> Result<(), SandboxStoreError>;
    fn list_sandboxes(owner: &SubjectId, page: &PageRequest) -> Result<Page<Sandbox>, SandboxStoreError>;
});
forward_lifecycle!(WorkspaceStore {
    fn create_workspace(workspace: Workspace) -> Result<(), SandboxStoreError>;
    fn get_workspace(id: &WorkspaceId) -> Result<Option<Workspace>, SandboxStoreError>;
    fn save_workspace(expected_revision: u64, workspace: Workspace) -> Result<(), SandboxStoreError>;
    fn list_workspaces(sandbox_id: &SandboxId, page: &PageRequest) -> Result<Page<Workspace>, SandboxStoreError>;
});
forward_lifecycle!(WorktreeStore {
    fn create_worktree(worktree: Worktree) -> Result<(), SandboxStoreError>;
    fn get_worktree(id: &WorktreeId) -> Result<Option<Worktree>, SandboxStoreError>;
    fn save_worktree(expected_revision: u64, worktree: Worktree) -> Result<(), SandboxStoreError>;
    fn list_worktrees(workspace_id: &WorkspaceId, page: &PageRequest) -> Result<Page<Worktree>, SandboxStoreError>;
});
forward_lifecycle!(AgentStore {
    fn create_agent(agent: Agent) -> Result<(), SandboxStoreError>;
    fn get_agent(id: &AgentId) -> Result<Option<Agent>, SandboxStoreError>;
    fn save_agent(expected_revision: u64, agent: Agent) -> Result<(), SandboxStoreError>;
    fn list_agents(owner: &SubjectId, page: &PageRequest) -> Result<Page<Agent>, SandboxStoreError>;
});
forward_lifecycle!(AgentLogStore {
    fn append_agent_log(agent_id: &AgentId, appended_at: String, kind: AgentLogKind) -> Result<AgentLogEntry, SandboxStoreError>;
    fn agent_log(agent_id: &AgentId, after: u64, limit: u16) -> Result<Vec<AgentLogEntry>, SandboxStoreError>;
});

#[async_trait::async_trait]
impl AgentWorkerStore for ScriptedCommitStore {
    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        self.inner.due_agent_work_filtered(now, limit, filter).await
    }
    async fn live_agent_connections(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        self.inner.live_agent_connections(page).await
    }
    async fn schedule_agent_connection_recovery(
        &self,
        request: AgentConnectionRecoveryRequest,
    ) -> Result<AgentConnectionRecoveryOutcome, SandboxStoreError> {
        self.inner.schedule_agent_connection_recovery(request).await
    }
    async fn due_agent_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        self.inner.due_agent_work(now, limit).await
    }
    async fn claim_agent_work(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.inner
            .claim_agent_work(id, holder, now, lease_expires_at)
            .await
    }
    async fn commit_agent_work(
        &self,
        mutation: AgentWorkMutation,
    ) -> Result<(), SandboxStoreError> {
        if let Some(result) = self.next_commit_override() {
            return result;
        }
        self.inner.commit_agent_work(mutation).await
    }
    async fn commit_agent_connection_work(
        &self,
        mutation: AgentWorkMutation,
        parents: AgentWorkPublicationParents,
    ) -> Result<(), SandboxStoreError> {
        if let Some(result) = self.next_commit_override() {
            return result;
        }
        self.inner
            .commit_agent_connection_work(mutation, parents)
            .await
    }
}

async fn claimed_step(
    step: AgentWorkStep,
    errors: Vec<Result<(), SandboxStoreError>>,
    wake: Option<broadcast::Sender<AgentId>>,
) -> (Harness, Arc<AgentWorker>, Agent, LiveAgentAttachment) {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness.admit("lease-handoff", Vec::new()).await;
    for _ in 0..4 {
        harness.run(&agent.id, harness.now).await;
    }
    let mut current = harness.stored(&agent.id).await;
    if current.work.step != step {
        let rev = current.revision;
        current.work.schedule(step, rfc3339_at(harness.now));
        current.revision += 1;
        harness.store.save_agent(rev, current).await.unwrap();
    }
    let stamp = rfc3339_at(harness.now);
    let claimed = harness
        .store
        .claim_agent_work(
            &agent.id,
            "agent-worker",
            stamp.clone(),
            rfc3339_at(harness.now + Duration::from_secs(18 * 60)),
        )
        .await
        .unwrap()
        .unwrap();
    let lease_secs = seconds_from_rfc3339(&claimed.work.lease.as_ref().unwrap().expires_at)
        .unwrap()
        - seconds_from_rfc3339(&stamp).unwrap();
    assert_eq!(
        lease_secs, 150,
        "{step:?} lease must be capped at 150s, got {lease_secs}s"
    );
    let target = Harness::target(&claimed);
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let attachment = match harness.registry.staged_attachment(&target, fence).unwrap() {
        Some(staged) => {
            harness.registry.publish_and_activate(&staged).unwrap();
            staged
        }
        None => {
            let (input, updates, _sender) = channels();
            let att = harness
                .registry
                .attach(
                    claimed.id.clone(),
                    target.conversation_id,
                    target.runtime_generation,
                    fence,
                    claimed.capabilities.clone(),
                    input,
                    updates,
                    Arc::new(NoopRecorder),
                )
                .unwrap();
            harness.registry.publish_and_activate(&att).unwrap();
            att
        }
    };
    let store = Arc::new(ScriptedCommitStore::new(harness.store.clone(), errors));
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    if let Some(wake) = wake {
        config = config.with_command_wake(wake);
    }
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store,
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        config,
    );
    (harness, worker, claimed, attachment)
}

#[tokio::test(start_paused = true)]
async fn publish_connection_retries_transient_unavailable_and_wakes_command_scheduler() {
    let (wake_tx, mut wake_rx) = broadcast::channel(8);
    let (harness, worker, claimed, attachment) = claimed_step(
        AgentWorkStep::PublishConnection,
        vec![
            Err(SandboxStoreError::Unavailable("transient pool blip".into())),
            Err(SandboxStoreError::Unavailable(
                "transient network blip".into(),
            )),
        ],
        Some(wake_tx),
    )
    .await;
    worker
        .finish_connection_publication(claimed.clone(), &attachment, None, harness.now)
        .await
        .unwrap();
    let after = harness.stored(&claimed.id).await;
    assert_eq!(after.work.step, AgentWorkStep::None);
    assert!(after.work.lease.is_none());
    assert_eq!(wake_rx.try_recv().unwrap(), claimed.id);
}

#[tokio::test(start_paused = true)]
async fn publish_connection_releases_lease_on_exhausted_unavailable_instead_of_stranding() {
    let errors = (0..9)
        .map(|i| Err(SandboxStoreError::Unavailable(format!("transient-{i}"))))
        .collect();
    let (harness, worker, claimed, attachment) =
        claimed_step(AgentWorkStep::PublishConnection, errors, None).await;
    worker
        .finish_connection_publication(claimed.clone(), &attachment, None, harness.now)
        .await
        .unwrap();
    let after = harness.stored(&claimed.id).await;
    assert_eq!(after.work.step, AgentWorkStep::PublishConnection);
    assert!(
        after.work.lease.is_none(),
        "PublishConnection lease must be explicitly released on exhausted Unavailable"
    );
    assert_eq!(after.work.attempts, 1);
    let ready_secs = seconds_from_rfc3339(&after.work.ready_at).unwrap();
    let now_secs = seconds_from_rfc3339(&rfc3339_at(harness.now)).unwrap();
    assert!(ready_secs <= now_secs + 3);
}

#[tokio::test(start_paused = true)]
async fn ambiguous_commit_preserves_short_capped_lease_without_starting_second_transaction() {
    let (harness, worker, claimed, attachment) = claimed_step(
        AgentWorkStep::PublishConnection,
        vec![Err(SandboxStoreError::Unavailable(
            "ambiguous commit: socket reset".into(),
        ))],
        None,
    )
    .await;
    let err = worker
        .finish_connection_publication(claimed.clone(), &attachment, None, harness.now)
        .await
        .unwrap_err();
    assert!(matches!(err, SandboxStoreError::Unavailable(_)));
    assert_eq!(harness.stored(&claimed.id).await, claimed);
}

#[tokio::test(start_paused = true)]
async fn dispatch_first_message_releases_lease_on_exhausted_publication_unavailable() {
    let errors = (0..8)
        .map(|i| Err(SandboxStoreError::Unavailable(format!("transient-{i}"))))
        .collect();
    let (harness, worker, claimed, _) =
        claimed_step(AgentWorkStep::DispatchFirstMessage, errors, None).await;
    worker
        .dispatch_first_message(claimed.clone(), harness.now)
        .await
        .unwrap();
    let after = harness.stored(&claimed.id).await;
    assert_eq!(after.work.step, AgentWorkStep::DispatchFirstMessage);
    assert!(
        after.work.lease.is_none(),
        "DispatchFirstMessage lease must be explicitly released on error"
    );
    assert_eq!(after.work.attempts, 1);
    let ready_secs = seconds_from_rfc3339(&after.work.ready_at).unwrap();
    let now_secs = seconds_from_rfc3339(&rfc3339_at(harness.now)).unwrap();
    assert!(ready_secs <= now_secs + 3);
}

#[tokio::test(start_paused = true)]
async fn same_connection_claim_tolerates_fence_noops_and_title_preference_updates() {
    let (harness, _, claimed, _) =
        claimed_step(AgentWorkStep::PublishConnection, Vec::new(), None).await;
    assert!(same_connection_claim(
        &claimed,
        &claimed,
        "agent-worker",
        harness.now
    ));
    let mut renamed = claimed.clone();
    renamed.revision += 1;
    renamed.conversation.preferences.title = Some("Renamed".into());
    renamed.conversation.preferences.revision += 1;
    assert!(same_connection_claim(
        &claimed,
        &renamed,
        "agent-worker",
        harness.now
    ));
    let mut with_first = claimed.clone();
    with_first.revision += 1;
    with_first.conversation.first_message = Some(
        FirstMessageRecord::new(&claimed.creation_key, "hello", rfc3339_at(harness.now)).unwrap(),
    );
    assert_eq!(
        with_first
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .state,
        FirstMessageDelivery::Queued
    );
    assert!(same_connection_claim(
        &claimed,
        &with_first,
        "agent-worker",
        harness.now
    ));
}
