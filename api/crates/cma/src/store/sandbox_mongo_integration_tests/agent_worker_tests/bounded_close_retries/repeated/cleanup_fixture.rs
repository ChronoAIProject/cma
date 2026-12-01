use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, EmptyAgentSkillResolver,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, ExecError, Outcome};
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder};
use layer3_adapter as adapter;
use layer3_adapter::wire::v4::{
    MutationProvenance, PurgeAgentSlotPayload, PurgeAgentSlotReceipt, PurgeAgentSlotRequest,
    PurgeAgentSlotResponse, RuntimeIdentity, StopAgentReceipt, StopAgentRequest, StopAgentResponse,
    WorktreeTarget,
};

pub(super) struct CleanupReceiver {
    inspection: adapter::RuntimeInspection,
    stopped: Mutex<Vec<StopAgentRequest>>,
    purged: Mutex<Vec<PurgeAgentSlotRequest>>,
    pub(super) failure: Mutex<Option<adapter::AdapterError>>,
}

#[async_trait::async_trait]
impl adapter::SandboxAdapter for CleanupReceiver {
    fn capabilities(&self) -> adapter::AdapterCapabilities {
        adapter::RuntimeContract::V4.capabilities()
    }

    async fn inspect_runtime(
        &self,
        request: &adapter::RuntimeAdoptionRequest,
    ) -> adapter::Result<Option<adapter::RuntimeInspection>> {
        let observed = &self.inspection.observation;
        assert_eq!(request.handle, observed.handle);
        assert_eq!(request.spec.sandbox_id, observed.sandbox_id);
        assert_eq!(request.generation, observed.generation);
        Ok(Some(self.inspection.clone()))
    }

    async fn purge_agent_slot(
        &self,
        handle: &adapter::RuntimeHandle,
        request: &PurgeAgentSlotRequest,
    ) -> adapter::Result<PurgeAgentSlotResponse> {
        assert_eq!(*handle, self.inspection.observation.handle);
        self.purged.lock().unwrap().push(request.clone());
        if let Some(error) = self.failure.lock().unwrap().clone() {
            return Err(error);
        }
        Ok(PurgeAgentSlotResponse::new(
            request.authority_fence,
            PurgeAgentSlotReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                slot: request.request.slot.clone(),
            },
        ))
    }

    async fn stop_agent(
        &self,
        handle: &adapter::RuntimeHandle,
        request: &StopAgentRequest,
    ) -> adapter::Result<StopAgentResponse> {
        assert_eq!(*handle, self.inspection.observation.handle);
        self.stopped.lock().unwrap().push(request.clone());
        if let Some(error) = self.failure.lock().unwrap().clone() {
            return Err(error);
        }
        Ok(StopAgentResponse::new(
            request.authority_fence,
            StopAgentReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                slot: request.request.slot.clone(),
                live_processes: 0,
            },
        ))
    }

    async fn provision(&self, _: &adapter::SandboxSpec) -> adapter::Result<adapter::RuntimeHandle> {
        panic!("Agent cleanup must use the existing runtime");
    }

    async fn reconnect_agent(
        &self,
        _: &adapter::RuntimeHandle,
        _: u64,
        _: &adapter::AgentOpenRequest,
        _: &str,
        _: tokio::sync::mpsc::Sender<adapter::ConversationUpdate>,
    ) -> adapter::Result<adapter::ConversationChannel> {
        panic!("Delete must not reconnect an Agent");
    }

    async fn resources(
        &self,
        _: &adapter::RuntimeHandle,
    ) -> adapter::Result<adapter::ResourceReading> {
        panic!("Delete must not read runtime usage");
    }

    async fn teardown(&self, _: &adapter::RuntimeHandle) -> adapter::Result<()> {
        panic!("Delete must not tear down the retained Sandbox");
    }
}

pub(super) fn cleanup_worker(
    f: &Fixture,
    runtime: &layer2_core::sandbox::RuntimeBinding,
    runtime_identity: &RuntimeIdentity,
) -> (Arc<AgentWorker>, Arc<CleanupReceiver>) {
    let receiver = Arc::new(CleanupReceiver {
        inspection: adapter::RuntimeInspection {
            observation: adapter::RuntimeObservation {
                sandbox_id: runtime_identity.sandbox_id.clone(),
                generation: runtime_identity.generation,
                handle: adapter::RuntimeHandle::new(&runtime.runtime_id),
                image_sha256: "fixture-image".into(),
                spec_fingerprint: "fixture-spec".into(),
                runtime_contract: adapter::RUNTIME_CONTRACT_VERSION.into(),
                lifecycle: adapter::RuntimeLifecycle {
                    state: "running".into(),
                    reason: None,
                },
            },
            status: Some(adapter::RuntimeStatus {
                agent_browser: false,
                agent_filesystem: false,
                agent_attachment_upload: false,
                agent_skill_install: false,
                agent_skill_upgrade: false,
                agent_model_catalog: false,
                exact_github_credential_route: false,
                github_repository_scope: false,
                sandbox_id: runtime_identity.sandbox_id.clone(),
                generation: runtime_identity.generation,
                home_identity: runtime_identity.home_identity.clone(),
                boot_id: runtime_identity.boot_id.clone(),
                installation_ready: true,
                credential_ready: true,
                restore_pending: false,
                agent_processes: 0,
            }),
        },
        stopped: Mutex::new(Vec::new()),
        purged: Mutex::new(Vec::new()),
        failure: Mutex::new(None),
    });
    let store = Arc::new(f.scoped.clone());
    let registry = Arc::new(crate::sandbox::LiveAgentRegistry::default());
    let mut config = AgentWorkerConfig::new("worker", "bounded-close-retry")
        .with_ownership(Some(f.coordinator.clone()));
    config.retry_delay = Duration::from_secs(1);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: receiver.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry,
        },
        config,
    );
    (worker, receiver)
}

pub(super) async fn run_numbered_cleanup(
    f: &Fixture,
    worker: &Arc<AgentWorker>,
) -> Result<Outcome, ExecError> {
    let controls = worker.mongo_controls(Arc::new(f.scoped.clone()));
    let agent = &f.agent;
    let authority = f.coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let candidates = controls
        .due_control_in(&scope, now, 2, &Default::default())
        .await
        .unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].id, agent.id);

    authority
        .run(async {
            let claim = controls
                .claim_control_in(&scope, &candidates[0], now, None)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                controls.confirm_claim(&claim).await.unwrap(),
                Confirmed::Applied(())
            );
            controls.run_control(&claim).await
        })
        .await
        .unwrap()
}

pub(super) async fn failure_worker(
    f: &mut Fixture,
    operation: MajorOpKind,
) -> (Arc<AgentWorker>, Arc<CleanupReceiver>) {
    let sandbox = f
        .readback
        .get_sandbox(&f.agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let identity = RuntimeIdentity {
        sandbox_id: sandbox.id.to_string(),
        generation: runtime.provision_generation.unwrap(),
        home_identity: home.identity().unwrap(),
        boot_id: runtime.boot_id.clone().unwrap(),
    };
    let (worker, receiver) = cleanup_worker(f, runtime, &identity);
    if operation == MajorOpKind::DeleteAgent {
        assert_eq!(
            run_numbered_cleanup(f, &worker).await.unwrap(),
            Outcome::Published
        );
        let stopped = f.readback.get_agent(&f.agent.id).await.unwrap().unwrap();
        assert_eq!(stopped.status, AgentStatus::Stopped);
        let at = layer2_core::now_rfc3339();
        f.store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&stopped),
                requested_at: at.clone(),
            })
            .await
            .unwrap();
        f.agent = f.claim(&at).await;
    }
    assert_eq!(f.agent.operation_lease().unwrap().op_kind, operation);
    (worker, receiver)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_delete_commits_only_the_exact_atomic_purge_receipt() {
    let mut f = Fixture::without_retained_failure(100).await;
    let sandbox = f
        .readback
        .get_sandbox(&f.agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let runtime_identity = RuntimeIdentity {
        sandbox_id: sandbox.id.to_string(),
        generation: runtime.provision_generation.unwrap(),
        home_identity: home.identity().unwrap(),
        boot_id: runtime.boot_id.clone().unwrap(),
    };

    let (worker, receiver) = cleanup_worker(&f, runtime, &runtime_identity);
    let stop = f.agent.operation_lease().unwrap().clone();
    assert_eq!(
        run_numbered_cleanup(&f, &worker).await.unwrap(),
        Outcome::Published
    );
    let stopped = f.readback.get_agent(&f.agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    let sent = receiver.stopped.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].authority_fence, stop.op_fence);
    assert_eq!(sent[0].request.slot.as_str(), stopped.id.as_str());
    assert_eq!(
        sent[0].request.rt_op_id,
        stop.effect_keys(stopped.id.as_str())
            .supervisor_operation_key("stop_agent")
            .as_str(),
    );

    let requested_at = layer2_core::now_rfc3339();
    f.store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: requested_at.clone(),
        })
        .await
        .unwrap();
    f.agent = f.claim(&requested_at).await;
    let agent = &f.agent;
    let authority = f.coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let lease = agent.operation_lease().unwrap();
    let workspace = f
        .readback
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = f
        .readback
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let operation_key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("purge_agent_slot")
        .to_string();
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let request = PurgeAgentSlotRequest::new_v4(
        lease.op_fence,
        PurgeAgentSlotPayload {
            rt_op_id: operation_key.clone(),
            slot: slot.clone(),
            worktree: Some(WorktreeTarget {
                workspace: workspace.name,
                name: worktree.name.clone(),
            }),
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: runtime_identity.clone(),
            workspace_id: Some(workspace.id.to_string()),
        },
    );
    let receipt = |fence| {
        PurgeAgentSlotResponse::new(
            fence,
            PurgeAgentSlotReceipt {
                rt_op_id: operation_key.clone(),
                slot: slot.clone(),
            },
        )
    };
    let before = f.row().await;
    let events = f
        .readback
        .sandbox_events(&sandbox.id, 0, 100)
        .await
        .unwrap();
    let wrong = receipt(lease.op_fence + 1);
    let at = layer2_core::now_rfc3339();
    assert_eq!(
        authority
            .run(
                f.scoped
                    .finish_active_agent_delete(agent, lease, &request, &wrong, &at)
            )
            .await
            .unwrap(),
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(f.row().await, before);
    assert_eq!(
        f.readback.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree.clone())
    );
    assert_eq!(
        f.readback
            .sandbox_events(&sandbox.id, 0, 100)
            .await
            .unwrap(),
        events
    );

    assert_eq!(
        run_numbered_cleanup(&f, &worker).await.unwrap(),
        Outcome::Published
    );
    assert_eq!(receiver.purged.lock().unwrap().as_slice(), &[request]);
    let saved = f.readback.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(saved.status, AgentStatus::Deleted);
    assert!(saved.operation_lease().is_none());
    assert_eq!(
        f.readback
            .get_worktree(&worktree.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed,
    );
    let row = f.row().await;
    let stored = row.get_document("agent_delete_finality").unwrap();
    assert_eq!(
        mongodb::bson::deserialize_from_document::<PurgeAgentSlotResponse>(stored.clone()).unwrap(),
        receipt(lease.op_fence),
    );
    let saved_events = f
        .readback
        .sandbox_events(&sandbox.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(&saved_events[..events.len()], events.as_slice());
    let terminal: Vec<_> = saved_events[events.len()..]
        .iter()
        .map(|event| event.kind.clone())
        .collect();
    assert_eq!(
        terminal,
        [
            SandboxEventKind::WorktreeRemoved {
                workspace_id: workspace.id,
                worktree_id: worktree.id
            },
            SandboxEventKind::AgentDeleted {
                agent_id: agent.id.clone()
            },
        ]
    );
    f.cleanup().await;
}

pub(super) async fn position(f: &mut Fixture, operation: MajorOpKind, effect: AgentEffect) {
    if operation == MajorOpKind::StopAgent {
        assert_eq!(effect, AgentEffect::CloseProcess);
        assert_eq!(f.agent.status, AgentStatus::Stopping);
        return;
    }

    assert_eq!(operation, MajorOpKind::DeleteAgent);
    let mut stopped = fixture::stop_publication(&f.agent, MINUTE);
    stopped
        .agent
        .work
        .receipts
        .push(fixture::close_receipt(&f.agent, MINUTE));
    f.store.commit_agent_work(stopped.clone()).await.unwrap();
    let deleting = f
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped.agent),
            requested_at: MINUTE.into(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(deleting.id, f.agent.id);
    f.agent = f.claim(MINUTE).await;
    assert_eq!(f.agent.status, AgentStatus::Deleting);
    assert_eq!(
        f.agent.operation_lease().unwrap().op_kind,
        MajorOpKind::DeleteAgent
    );
    if effect == AgentEffect::CloseProcess {
        return;
    }

    let mut worktree = f
        .store
        .get_worktree(&f.agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    worktree.transition(WorktreeStatus::Removing).unwrap();
    replace_worktree_fixture(&f.store, &worktree).await;
    if effect == AgentEffect::RemoveHome {
        assert!(!f
            .agent
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.effect == AgentEffect::RemoveHome));
        return;
    }

    assert_eq!(effect, AgentEffect::RemoveWorktree);
    let lease = f.agent.operation_lease().unwrap();
    f.agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::RemoveHome,
        operation_id: lease
            .effect_keys(f.agent.id.as_str())
            .supervisor_operation_key("remove_home")
            .to_string(),
        request_sha256: "b".repeat(64),
        completed_at: MINUTE.into(),
    });
    replace_agent_fixture(&f.store, &f.agent).await;
}
