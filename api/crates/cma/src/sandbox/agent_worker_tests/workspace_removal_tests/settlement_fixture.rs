use super::*;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentConnectionRecoveryOutcome,
    AgentConnectionRecoveryRequest, AgentLogStore, AgentStore, AgentWorkDiscovery,
    AgentWorkMutation, AgentWorkPublication, AgentWorkPublicationParents, AgentWorkerStore, Page,
    PageRequest, SandboxStore, SandboxStoreError, WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::{AgentLogEntry, Worktree};
use layer3_adapter::hosted::{HostedAgentOpenSettings, HostedBackend};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{
    AgentOpenReceipt, FencedReceipt, FencedRequest, RequestFrame, ResponseFrame, WireFailure,
};
use layer3_adapter::{AgentLaunch, ConversationChannel, RuntimeObservation};
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;

#[tokio::test]
async fn workspace_paused_memory_removal_keeps_exact_incarnation_tombstones() {
    use layer2_core::sandbox::store::{WorkspaceAdmission, WorkspaceAdmissionKind};
    use layer2_core::sandbox::WorktreeStatus;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let store = &harness.store;
    let original = &harness.workspace;
    let at = rfc3339_at(harness.now);
    let mut agent = harness.admit("offline-removal", Vec::new()).await;
    let mut tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let checkout = tree.path.clone();
    tree.status = WorktreeStatus::Removed;
    tree.path = format!("{}/.worktrees/substitute", original.path);
    tree.revision += 1;
    store
        .save_worktree(tree.revision - 1, tree.clone())
        .await
        .unwrap();
    agent.status = AgentStatus::Deleted;
    agent.deleted_at = Some(at.clone());
    agent.revision += 1;
    store
        .save_agent(agent.revision - 1, agent.clone())
        .await
        .unwrap();

    let active = store
        .get_sandbox(&original.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut paused = active.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.revision += 1;
    store
        .save_sandbox(active.revision, paused.clone())
        .await
        .unwrap();
    let request_count = harness.backend.requests().await.len();
    let before_events = store.sandbox_events(&paused.id, 0, 100).await.unwrap();
    assert!(matches!(
        store
            .begin_workspace_removal(&original.id, &original.owner, at.clone())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap().as_ref(),
        Some(original)
    );
    assert!(store
        .pending_workspace_removal_paths(&paused)
        .unwrap()
        .is_empty());
    assert_eq!(
        store.sandbox_events(&paused.id, 0, 100).await.unwrap(),
        before_events
    );

    tree.path = checkout;
    tree.revision += 1;
    store.save_worktree(tree.revision - 1, tree).await.unwrap();
    let removed = store
        .begin_workspace_removal(&original.id, &original.owner, at.clone())
        .await
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    let mut expected = vec![
        (original.id.to_string(), original.path.clone()),
        (
            agent.id.to_string(),
            format!("/home/cma/.cma/agents/{}", agent.id),
        ),
    ];
    expected.sort_unstable();
    assert_eq!(
        store.pending_workspace_removal_paths(&paused).unwrap(),
        expected
    );
    let mut different_home = paused.clone();
    different_home.lifecycle.home = None;
    assert_eq!(
        store.pending_workspace_removal_paths(&different_home),
        Err(SandboxStoreError::Conflict)
    );

    let successor = preparing_workspace(&harness, &original.name, &at);
    assert_ne!(successor.id, original.id);
    assert_eq!(successor.path, original.path);
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: successor.clone(),
            kind: WorkspaceAdmissionKind::Manual,
            event_at: at.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .begin_workspace_removal(&original.id, &original.owner, at)
            .await
            .unwrap(),
        removed
    );
    assert_eq!(
        store.get_workspace(&successor.id).await.unwrap(),
        Some(successor)
    );
    let current = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(
        store.pending_workspace_removal_paths(&current).unwrap(),
        expected
    );
    assert_eq!(
        store
            .sandbox_events(&current.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|event| {
                matches!(&event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id }
                if workspace_id == &original.id)
            })
            .count(),
        1
    );
    assert_eq!(harness.backend.requests().await.len(), request_count);
}

pub(super) struct OwnerStopTestStore {
    pub(super) inner: Arc<InMemorySandboxStore>,
    pub(super) has_receipt: AtomicBool,
    pub(super) receipt_failures: Mutex<VecDeque<SandboxStoreError>>,
    pub(super) workspace_read_failures: Mutex<VecDeque<SandboxStoreError>>,
    pub(super) publish_outcomes: Mutex<VecDeque<Result<AgentWorkPublication, SandboxStoreError>>>,
    pub(super) try_publish_calls: AtomicUsize,
}

impl OwnerStopTestStore {
    pub(super) fn new(inner: Arc<InMemorySandboxStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            has_receipt: AtomicBool::new(true),
            receipt_failures: Mutex::default(),
            workspace_read_failures: Mutex::default(),
            publish_outcomes: Mutex::default(),
            try_publish_calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl SandboxStore for OwnerStopTestStore {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }

    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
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

#[async_trait::async_trait]
impl WorkspaceStore for OwnerStopTestStore {
    async fn create_workspace(&self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        self.inner.create_workspace(workspace).await
    }

    async fn get_workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        if let Some(error) = self.workspace_read_failures.lock().unwrap().pop_front() {
            return Err(error);
        }
        self.inner.get_workspace(id).await
    }

    async fn save_workspace(
        &self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        self.inner
            .save_workspace(expected_revision, workspace)
            .await
    }

    async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        self.inner.list_workspaces(sandbox_id, page).await
    }
}

#[async_trait::async_trait]
impl WorktreeStore for OwnerStopTestStore {
    async fn create_worktree(&self, worktree: Worktree) -> Result<(), SandboxStoreError> {
        self.inner.create_worktree(worktree).await
    }

    async fn get_worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>, SandboxStoreError> {
        self.inner.get_worktree(id).await
    }

    async fn save_worktree(
        &self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError> {
        self.inner.save_worktree(expected_revision, worktree).await
    }

    async fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        page: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError> {
        self.inner.list_worktrees(workspace_id, page).await
    }
}

#[async_trait::async_trait]
impl AgentStore for OwnerStopTestStore {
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

#[async_trait::async_trait]
impl AgentLogStore for OwnerStopTestStore {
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

#[async_trait::async_trait]
impl AgentWorkerStore for OwnerStopTestStore {
    async fn has_owner_stop_receipt(&self, agent: &Agent) -> Result<bool, SandboxStoreError> {
        if let Some(error) = self.receipt_failures.lock().unwrap().pop_front() {
            return Err(error);
        }
        Ok(self.has_receipt.load(Ordering::SeqCst)
            && agent.requested_stop_reason == Some(AgentStopReason::Owner)
            && agent
                .work
                .receipts
                .iter()
                .any(|receipt| receipt.step == AgentWorkStep::CloseProcess))
    }

    async fn try_publish_agent_work(
        &self,
        mutation: AgentWorkMutation,
        parents: AgentWorkPublicationParents,
    ) -> Result<AgentWorkPublication, SandboxStoreError> {
        self.try_publish_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(outcome) = self.publish_outcomes.lock().unwrap().pop_front() {
            return outcome;
        }
        let sandbox = self
            .inner
            .get_sandbox(&mutation.agent.sandbox_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        let workspace = self
            .inner
            .get_workspace(&mutation.agent.workspace_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        let worktree = self
            .inner
            .get_worktree(&mutation.agent.worktree_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if sandbox.revision != parents.sandbox_revision
            || workspace.revision != parents.workspace_revision
            || worktree.revision != parents.worktree_revision
        {
            return Err(SandboxStoreError::Conflict);
        }
        self.inner.commit_agent_work(mutation).await?;
        Ok(AgentWorkPublication::Published)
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

    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        self.inner.due_agent_work_filtered(now, limit, filter).await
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
        self.inner.commit_agent_work(mutation).await
    }
}

pub(super) struct ProofTestBackend {
    pub(super) backend: InMemoryHostedBackend,
    pub(super) restart_supported: AtomicBool,
    pub(super) status_failures: Mutex<VecDeque<AdapterError>>,
    pub(super) close_proof_failures: Mutex<VecDeque<Result<WireFailure, AdapterError>>>,
    pub(super) close_proofs: AtomicUsize,
}

impl ProofTestBackend {
    pub(super) fn new(backend: InMemoryHostedBackend) -> Arc<Self> {
        Arc::new(Self {
            backend,
            restart_supported: AtomicBool::new(false),
            status_failures: Mutex::default(),
            close_proof_failures: Mutex::default(),
            close_proofs: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl HostedBackend for ProofTestBackend {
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
        if let RequestFrame::ProveAgentProcessClosed(proof) = &request {
            self.close_proofs.fetch_add(1, Ordering::SeqCst);
            if let Some(injected) = self.close_proof_failures.lock().unwrap().pop_front() {
                return match injected {
                    Ok(failure) => Ok(ResponseFrame::Failure(failure)),
                    Err(error) => Err(error),
                };
            }
            return Ok(ResponseFrame::ProveAgentProcessClosed(proof.clone()));
        }
        if matches!(request, RequestFrame::RuntimeStatus(_)) {
            if let Some(error) = self.status_failures.lock().unwrap().pop_front() {
                return Err(error);
            }
        }
        match self.backend.exchange(handle, request).await? {
            ResponseFrame::RuntimeStatus(mut status) => {
                status.agent_process_restart = self.restart_supported.load(Ordering::SeqCst);
                Ok(ResponseFrame::RuntimeStatus(status))
            }
            response => Ok(response),
        }
    }

    async fn open_agent(
        &self,
        handle: &RuntimeHandle,
        launch: FencedRequest<AgentLaunch>,
        resume: Option<String>,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<(ConversationChannel, FencedReceipt<AgentOpenReceipt>)> {
        self.backend
            .open_agent(handle, launch, resume, settings, updates)
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}
