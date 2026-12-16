use super::*;
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::RuntimeObservation;
use std::collections::VecDeque;

pub(super) async fn run_next_removal_pass(
    worker: &WorkspaceWorker,
    id: &WorkspaceId,
) -> Result<(), SandboxStoreError> {
    use layer2_core::sandbox::lifecycle::ActiveOpLease;

    // Ordinary work may requeue before its numbered custody expires.
    tokio::time::timeout(
        ActiveOpLease::LEASE_DURATION + Duration::from_secs(5),
        async {
            loop {
                if worker.run_one(id, SystemTime::now()).await? {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        },
    )
    .await
    .expect("Workspace removal did not resume after the numbered claim expired")
}

pub(super) async fn admit_ready_agent(harness: &Harness, key: &str) -> Agent {
    use super::super::startup_scheduling_tests::{claim_memory_startup, memory_startup_receipt};
    use layer2_core::sandbox::store::AgentStartupPublication;

    let agent = harness.admit(key, Vec::new()).await;
    let claim = claim_memory_startup(harness, &agent).await;
    let receipt = memory_startup_receipt(harness, &claim).await;
    let published = harness
        .store
        .publish_startup_ready(&claim, &receipt, &rfc3339_at(SystemTime::now()))
        .await
        .unwrap();
    assert_eq!(published, AgentStartupPublication::Committed);
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    ready
}

pub(super) async fn assert_new_child_refused(harness: &Harness, agent: &Agent) {
    let result = harness
        .store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: None,
            owner: harness.workspace.owner.clone(),
            workspace_id: harness.workspace.id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: agent.profile.clone(),
            capabilities: agent.capabilities.clone(),
            title: None,
            first_message: None,
            origin: AgentOrigin::Manual,
            creation_key: "after-removal".into(),
            event_at: rfc3339_at(SystemTime::now()),
        })
        .await;
    assert!(matches!(result, Err(SandboxStoreError::WorkspaceNotReady)));
}

// The memory fixture has no shard-routed Agent dispatcher. Use its guarded
// publication entry points with the real numbered receiver receipts.
pub(super) async fn settle_memory_removal_control(harness: &Harness, id: &AgentId) {
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{AgentWorkMutation, VersionedWorktree};
    use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotRequest, WorktreeTarget};

    let store = &harness.store;
    let mut current = harness.stored(id).await;
    let admitted = current.operation_lease().unwrap();
    // A simulated worker pass can advance beyond the store's wall clock.
    let updated_ms = layer2_core::seconds_from_rfc3339(&current.updated_at).unwrap() * 1_000;
    let claim_at = admitted.lease_until_ms.max(updated_ms as i64);
    let lease = admitted
        .take_over("workspace-removal-agent".into(), claim_at)
        .unwrap();
    let at = rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_millis(claim_at as u64));
    current.hydrate_operation_lease(Some(lease.clone()));
    current.revision += 1;
    store
        .save_agent(current.revision - 1, current.clone())
        .await
        .unwrap();
    let mut tree = store
        .get_worktree(&current.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let expected_tree_revision = tree.revision;
    let runtime = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap();
    let provenance = MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: runtime.sandbox_id,
            generation: runtime.generation,
            home_identity: runtime.home_identity,
            boot_id: runtime.boot_id,
        },
        workspace_id: Some(current.workspace_id.to_string()),
    };

    let mut next = current.clone();
    let mut logs = Vec::new();
    let event;
    let mut stop = None;
    let mut purge = None;
    let keys = lease.effect_keys(id.as_str());
    let slot = AgentSlot::new(id.as_str());
    if lease.op_kind == MajorOpKind::StopAgent {
        let request = StopAgentRequest::new_v4(
            lease.op_fence,
            StopAgentPayload {
                rt_op_id: keys.supervisor_operation_key("stop_agent").to_string(),
                slot,
            },
            provenance,
        );
        stop = Some(
            harness
                .adapter
                .stop_agent(&harness.runtime, &request)
                .await
                .unwrap(),
        );
        logs.extend(next.settle_owner_stop(&at).unwrap());
        next.work.settle(at.clone());
        next.transition(
            AgentStatus::Stopped,
            at.clone(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
        if tree.status == WorktreeStatus::Creating {
            tree.transition(WorktreeStatus::Failed).unwrap();
        }
        logs.push(AgentLogKind::Stopped {
            reason: AgentStopReason::Owner.as_str().into(),
        });
        event = SandboxEventKind::AgentStatusChanged {
            agent_id: id.clone(),
            from: AgentStatus::Stopping,
            to: AgentStatus::Stopped,
        };
    } else {
        assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
        let request = PurgeAgentSlotRequest::new_v4(
            lease.op_fence,
            PurgeAgentSlotPayload {
                rt_op_id: keys
                    .supervisor_operation_key("purge_agent_slot")
                    .to_string(),
                slot,
                worktree: Some(WorktreeTarget {
                    workspace: harness.workspace.name.clone(),
                    name: tree.name.clone(),
                }),
            },
            provenance,
        );
        purge = Some(
            harness
                .adapter
                .purge_agent_slot(&harness.runtime, &request)
                .await
                .unwrap(),
        );
        next.work.cleanup_debt.clear();
        next.work.settle(at.clone());
        next.transition(AgentStatus::Deleted, at.clone(), None)
            .unwrap();
        tree.status = WorktreeStatus::Removed;
        tree.revision += 1;
        logs.push(AgentLogKind::Deleted);
        event = SandboxEventKind::AgentDeleted {
            agent_id: id.clone(),
        };
    }

    next.conversation.last_seq += logs.len() as u64;
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member,
        fence: lease.op_fence,
        agent: next,
        worktree: (tree.revision != expected_tree_revision).then_some(VersionedWorktree {
            expected_revision: expected_tree_revision,
            worktree: tree,
        }),
        appended_at: at,
        sandbox_event: Some(event),
        agent_logs: logs,
    };
    if let Some(receipt) = stop.as_ref() {
        store.commit_agent_stop(mutation, receipt).unwrap();
    } else {
        store
            .commit_agent_delete(mutation, purge.as_ref().unwrap())
            .unwrap();
    }
}

#[tokio::test]
async fn workspace_paused_memory_removal_keeps_exact_incarnation_tombstones() {
    use layer2_core::sandbox::store::{WorkspaceAdmission, WorkspaceAdmissionKind};
    use layer2_core::sandbox::WorktreeStatus;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let store = &harness.store;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let agent = harness.admit("offline-removal", Vec::new()).await;
    let original = store
        .get_workspace(&harness.workspace.id)
        .await
        .unwrap()
        .unwrap();
    let mut tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let checkout = tree.path.clone();
    tree.path = format!("{}/.worktrees/substitute", original.path);
    tree.revision += 1;
    store
        .save_worktree(tree.revision - 1, tree.clone())
        .await
        .unwrap();

    let paused = super::cascade_regression_tests::guarded_pause(&harness, now).await;
    assert_eq!(
        harness.stored(&agent.id).await.status,
        AgentStatus::Starting
    );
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
        Some(&original)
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
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Deleted);
    assert_eq!(
        store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    let mut expected = vec![
        (original.id.to_string(), original.path.clone()),
        (
            agent.id.to_string(),
            format!("/home/cma/.cma/agents/{}/home", agent.id),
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

pub(super) enum StopFault {
    ProviderUnavailable,
    AcknowledgementLost,
    StaleAcknowledgement,
    WorkspaceRevisionChanged {
        store: Arc<crate::store::MongoSandboxStore>,
        workspace: Box<Workspace>,
    },
    PublicationAborted {
        client: mongodb::Client,
        app_name: String,
        transient: bool,
    },
}

pub(super) struct ProofTestBackend {
    pub(super) backend: InMemoryHostedBackend,
    pub(super) faults: Arc<Mutex<VecDeque<StopFault>>>,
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
        self.backend.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if !matches!(request, HostedMutation::Stop(_)) {
            return self.backend.exchange_mutation(handle, request).await;
        }
        let fault = self.faults.lock().unwrap().pop_front();
        if matches!(fault, Some(StopFault::ProviderUnavailable)) {
            return Err(AdapterError::Unavailable("runtime Stop timed out".into()));
        }
        let mut receipt = self.backend.exchange_mutation(handle, request).await?;
        match fault {
            Some(StopFault::AcknowledgementLost) => {
                return Err(AdapterError::Unavailable(
                    "Stop acknowledgement was lost".into(),
                ));
            }
            Some(StopFault::StaleAcknowledgement) => {
                let HostedMutationReceipt::Stop(acknowledgement) = &mut receipt else {
                    unreachable!("Stop must return a typed Stop acknowledgement");
                };
                acknowledgement.authority_fence -= 1;
            }
            Some(StopFault::WorkspaceRevisionChanged {
                store,
                mut workspace,
            }) => {
                let revision = workspace.revision;
                workspace.revision += 1;
                store.save_workspace(revision, *workspace).await.unwrap();
            }
            Some(StopFault::PublicationAborted {
                client,
                app_name,
                transient,
            }) => {
                use mongodb::bson::doc;
                let mut data = doc! {
                    "appName": app_name,
                    "failCommands": ["commitTransaction"],
                    "errorCode": if transient { 112_i32 } else { 121_i32 },
                };
                if transient {
                    data.insert("errorLabels", vec!["TransientTransactionError"]);
                }
                client
                    .database("admin")
                    .run_command(doc! {
                        "configureFailPoint": "failCommand",
                        "mode": {"times": 1},
                        "data": data,
                    })
                    .await
                    .unwrap();
            }
            None | Some(StopFault::ProviderUnavailable) => {}
        }
        Ok(receipt)
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}
