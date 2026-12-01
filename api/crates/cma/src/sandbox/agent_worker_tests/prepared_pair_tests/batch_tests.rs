use super::*;
use layer3_adapter::{wire::v4, *};
use std::sync::atomic::AtomicBool;

#[path = "continuation_tests.rs"]
mod continuation_tests;
use continuation_tests::ReplayChange;

pub(super) struct ObservedAdapter {
    inner: Arc<dyn SandboxAdapter>,
    store: Arc<InMemorySandboxStore>,
    agent_id: AgentId,
    support: AtomicBool,
    pub(super) inspections: AtomicUsize,
    pub(super) batches: AtomicUsize,
    pub(super) individual: AtomicUsize,
    pub(super) lose_response: AtomicBool,
    pub(super) requests: Mutex<Vec<v4::PrepareAgentResourcesRequest>>,
    pub(super) receipts: Mutex<Vec<v4::PrepareAgentResourcesResponse>>,
    pub(super) refuse_inspection: AtomicBool,
    opens: AtomicUsize,
    refuse_open: AtomicBool,
    admit_first_prompt: AtomicBool,
    after_replay: Mutex<Option<ReplayChange>>,
}

#[async_trait::async_trait]
impl SandboxAdapter for ObservedAdapter {
    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        self.inspections.fetch_add(1, Ordering::SeqCst);
        if self.refuse_inspection.load(Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fresh process proof unavailable".into(),
            ));
        }
        let inspected = self
            .inner
            .inspect_runtime(request)
            .await?
            .ok_or_else(|| AdapterError::Unavailable("inspected runtime is absent".into()))?;
        assert!(inspected.status.is_some());
        Ok(Some(inspected))
    }

    async fn prepare_agent_resources(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PrepareAgentResourcesRequest,
    ) -> layer3_adapter::Result<v4::PrepareAgentResourcesResponse> {
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(request.clone());
        if !self.support.load(Ordering::SeqCst) {
            return Err(AdapterError::Unsupported(
                "retained runtime refused prepared resource transfer".into(),
            ));
        }
        let agent = self.store.get_agent(&self.agent_id).await.unwrap().unwrap();
        assert_eq!(
            agent.work.cleanup_debt.len(),
            2,
            "both intents precede either effect"
        );
        assert!(agent.work.receipts.is_empty());
        assert_eq!(
            agent.work.lease.as_ref().unwrap().fence,
            request.authority_fence
        );
        assert_eq!(
            request.request.resources.agent_id.as_str(),
            agent.id.as_str()
        );
        assert!(request.authority_fence > 0);
        let provenance = request
            .provenance
            .as_ref()
            .expect("admitted receiver provenance");
        assert_eq!(provenance.runtime.sandbox_id, agent.sandbox_id.as_str());
        assert_eq!(
            provenance.workspace_id.as_deref(),
            Some(agent.workspace_id.as_str())
        );
        assert_eq!(
            agent.work.warm_conversation_id.as_deref(),
            Some(request.request.conversation_id.0.as_ref())
        );
        let receipt = self.inner.prepare_agent_resources(handle, request).await?;
        self.receipts.lock().unwrap().push(receipt.clone());
        if self.admit_first_prompt.swap(false, Ordering::SeqCst) {
            self.admit_first_prompt(&agent).await;
        }
        let change = self.after_replay.lock().unwrap().take();
        if let Some(change) = change {
            change.apply(self).await;
        }
        if self.lose_response.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "response lost after the prepared resource mutation".into(),
            ));
        }
        Ok(receipt)
    }

    fn capabilities(&self) -> AdapterCapabilities {
        self.inner.capabilities()
    }

    async fn provision(&self, spec: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(spec).await
    }

    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapRuntimeRequest,
    ) -> layer3_adapter::Result<v4::BootstrapRuntimeResponse> {
        self.inner.bootstrap_runtime(handle, request).await
    }

    async fn initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InitializeWorkspaceRequest,
    ) -> layer3_adapter::Result<v4::InitializeWorkspaceResponse> {
        self.inner.initialize_workspace(handle, request).await
    }

    async fn remove_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RemoveWorkspaceRequest,
    ) -> layer3_adapter::Result<v4::RemoveWorkspaceResponse> {
        self.inner.remove_workspace(handle, request).await
    }

    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &v4::OpenAgentCompleteRequest,
    ) -> layer3_adapter::Result<v4::OpenAgentCompleteResponse> {
        self.individual.fetch_add(1, Ordering::SeqCst);
        self.observe_open(request.authority_fence).await?;
        self.inner.open_agent_complete(handle, request).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        conversation_id: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.observe_open(authority_fence).await?;
        self.inner
            .reconnect_agent(handle, authority_fence, request, conversation_id, updates)
            .await
    }

    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::StopAgentRequest,
    ) -> layer3_adapter::Result<v4::StopAgentResponse> {
        self.inner.stop_agent(handle, request).await
    }

    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PurgeAgentSlotRequest,
    ) -> layer3_adapter::Result<v4::PurgeAgentSlotResponse> {
        self.inner.purge_agent_slot(handle, request).await
    }

    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestartAgentRequest,
    ) -> layer3_adapter::Result<v4::RestartAgentResponse> {
        self.inner.restart_agent(handle, request).await
    }

    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<v4::RestoreAndReopenBatchResponse> {
        self.inner.restore_and_reopen_batch(handle, request).await
    }

    async fn rotate_credential(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RotateCredentialRequest,
    ) -> layer3_adapter::Result<v4::RotateCredentialResponse> {
        self.inner.rotate_credential(handle, request).await
    }

    async fn resources(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        self.inner.resources(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

pub(super) fn use_adapter(
    harness: &mut Harness,
    agent: &Agent,
    supported: bool,
) -> Arc<ObservedAdapter> {
    let adapter = Arc::new(ObservedAdapter {
        inner: harness.adapter.clone(),
        store: harness.store.clone(),
        agent_id: agent.id.clone(),
        support: AtomicBool::new(supported),
        inspections: AtomicUsize::new(0),
        batches: AtomicUsize::new(0),
        individual: AtomicUsize::new(0),
        lose_response: AtomicBool::new(false),
        requests: Mutex::new(Vec::new()),
        receipts: Mutex::new(Vec::new()),
        refuse_inspection: AtomicBool::new(false),
        opens: AtomicUsize::new(0),
        refuse_open: AtomicBool::new(false),
        admit_first_prompt: AtomicBool::new(false),
        after_replay: Mutex::new(None),
    });
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    config.lease_duration = Duration::from_secs(30);
    config.retry_delay = Duration::from_secs(1);
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter: adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        config,
    );
    adapter
}

#[tokio::test]
async fn prepared_batch_uses_only_freshly_advertised_capability_and_keeps_both_receipts() {
    for supported in [false, true] {
        let (mut harness, agent) = prepared().await;
        let adapter = use_adapter(&mut harness, &agent, supported);
        let claimed = claim(&harness, &agent, harness.now).await;
        harness
            .worker
            .replay_prepared_for_test(claimed, harness.now)
            .await
            .unwrap();
        assert_eq!(adapter.inspections.load(Ordering::SeqCst), 1);
        assert_eq!(adapter.batches.load(Ordering::SeqCst), 1);
        assert_eq!(adapter.individual.load(Ordering::SeqCst), 0);
        let completed = harness.stored(&agent.id).await;
        if supported {
            assert_eq!(adapter.receipts.lock().unwrap().len(), 1);
            assert_eq!(completed.work.step, AgentWorkStep::OpenConversation);
            assert_eq!(completed.work.receipts.len(), 2);
            assert!(completed.work.cleanup_debt.is_empty());
        } else {
            assert!(adapter.receipts.lock().unwrap().is_empty());
            assert!(completed.work.receipts.is_empty());
            assert!(completed.conversation.conversation_id.is_none());
            assert_ne!(completed.status, AgentStatus::Ready);
        }
    }
}

#[tokio::test]
async fn prepared_batch_lost_reply_keeps_debts_without_fallback_and_reinspects_on_retry() {
    for retained_support in [false, true] {
        let (mut harness, agent) = prepared().await;
        let adapter = use_adapter(&mut harness, &agent, true);
        adapter.lose_response.store(true, Ordering::SeqCst);
        let claimed = claim(&harness, &agent, harness.now).await;
        harness
            .worker
            .replay_prepared_for_test(claimed, harness.now)
            .await
            .unwrap();
        assert_eq!(adapter.batches.load(Ordering::SeqCst), 1);
        assert_eq!(
            adapter.individual.load(Ordering::SeqCst),
            0,
            "ambiguous effects must not fall back"
        );
        let pending = harness.stored(&agent.id).await;
        assert_eq!(pending.work.cleanup_debt.len(), 2);
        assert!(pending.work.receipts.is_empty());
        adapter.support.store(retained_support, Ordering::SeqCst);
        let later = harness.now + Duration::from_secs(2);
        let claimed = claim(&harness, &pending, later).await;
        harness
            .worker
            .replay_prepared_for_test(claimed, later)
            .await
            .unwrap();
        assert_eq!(adapter.inspections.load(Ordering::SeqCst), 2);
        assert_eq!(adapter.batches.load(Ordering::SeqCst), 2);
        assert_eq!(adapter.individual.load(Ordering::SeqCst), 0);
        let completed = harness.stored(&agent.id).await;
        if retained_support {
            assert_eq!(completed.work.receipts.len(), 2);
            assert!(completed.work.cleanup_debt.is_empty());
            let receipts = adapter.receipts.lock().unwrap();
            assert_eq!(receipts.len(), 2);
            assert_eq!(receipts[0].receipt, receipts[1].receipt);
        } else {
            assert_eq!(adapter.receipts.lock().unwrap().len(), 1);
            assert_eq!(completed.work.cleanup_debt.len(), 2);
            assert!(completed.work.receipts.is_empty());
            assert!(completed.conversation.conversation_id.is_none());
            assert_ne!(completed.status, AgentStatus::Ready);
        }
    }
}

#[tokio::test]
async fn prepared_batch_refuses_missing_fresh_inspection_without_any_resource_effect() {
    let (mut harness, agent) = prepared().await;
    let adapter = use_adapter(&mut harness, &agent, true);
    adapter.refuse_inspection.store(true, Ordering::SeqCst);
    let claimed = claim(&harness, &agent, harness.now).await;
    assert!(harness
        .worker
        .replay_prepared_for_test(claimed, harness.now)
        .await
        .is_err());
    assert_eq!(adapter.batches.load(Ordering::SeqCst), 0);
    assert_eq!(adapter.individual.load(Ordering::SeqCst), 0);
    assert!(harness.stored(&agent.id).await.work.cleanup_debt.is_empty());
}

impl ObservedAdapter {
    pub(super) fn first_message_after_replay(&self) {
        self.admit_first_prompt.store(true, Ordering::SeqCst);
    }

    async fn admit_first_prompt(&self, agent: &Agent) {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let result = self
            .store
            .admit_agent_reusing_profile(AgentAdmission {
                binding: None,
                created_by: None,
                owner: agent.owner.clone(),
                workspace_id: agent.workspace_id.clone(),
                agent_id: AgentId::generate(),
                worktree_id: WorktreeId::generate(),
                profile: agent.profile.clone(),
                capabilities: agent.capabilities.clone(),
                title: None,
                first_message: Some(
                    FirstMessageRecord::new(
                        "trigger-race",
                        "Inspect the workspace",
                        &agent.updated_at,
                    )
                    .unwrap(),
                ),
                origin: AgentOrigin::Trigger {
                    trigger_id: "trigger-race".into(),
                    launch_id: "launch-race".into(),
                },
                creation_key: "trigger-race".into(),
                event_at: agent.updated_at.clone(),
            })
            .await
            .unwrap();
        assert!(matches!(result, AgentAdmissionResult::Existing(_)));
        let mut current = self.store.get_agent(&agent.id).await.unwrap().unwrap();
        let revision = current.revision;
        current.title = Some("Owner's title during startup".into());
        current.revision += 1;
        self.store.save_agent(revision, current).await.unwrap();
    }

    async fn observe_open(&self, fence: u64) -> layer3_adapter::Result<()> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        let agent = self.store.get_agent(&self.agent_id).await.unwrap().unwrap();
        assert_eq!(agent.work.step, AgentWorkStep::OpenConversation);
        assert_eq!(agent.work.lease.as_ref().unwrap().fence, fence);
        assert_eq!(agent.work.receipts.len(), 2);
        assert_eq!(agent.work.cleanup_debt.len(), 1);
        assert_eq!(
            agent.work.cleanup_debt[0].step,
            AgentWorkStep::OpenConversation
        );
        if self.refuse_open.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fresh command authority unavailable".into(),
            ));
        }
        Ok(())
    }
}
