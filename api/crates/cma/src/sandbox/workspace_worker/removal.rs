use std::time::{Duration, SystemTime};

use cma_operation_runner::fenced_timeout::create_workspace_rules::workspace_parent_authority_fold;
use cma_operation_runner::fenced_timeout::remove_workspace::{
    RemovalClaim, RemovalResponse, RemovalRetry, RemoveWorkspacePort,
};
use cma_operation_runner::fenced_timeout::remove_workspace_rules::{
    plan_removal_request, removal_authority_observation, RemovalAuthority, RemovalParent,
    RemovalRequestError,
};
use cma_operation_runner::fenced_timeout::run_remove_workspace;
use cma_operation_runner::removal::RemovalChildScope;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthority};
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use layer3_adapter::wire::v4::{
    RemoveWorkspacePayload, RemoveWorkspaceRequest, RemoveWorkspaceResponse,
};
use layer3_adapter::{AdapterError, AgentSlot};

use crate::sandbox::lifecycle_diagnostics::{End, Operation};

use super::support::WorkerFailure;
use super::WorkspaceWorker;

// formal: blocked — Resolve shared runtime provenance and serialize the exact effect key and child roster selected by the Runner request plan. | Runtime wire serialization | Shared provenance and the Runner inventory plan choose the inputs before the original wire request is encoded. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
pub(super) fn removal_request(
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    originating_fence: u64,
    children: &[Agent],
) -> Result<RemoveWorkspaceRequest, SandboxStoreError> {
    let workspace_scope = RemovalChildScope {
        workspace_id: workspace.id.as_str(),
        sandbox_id: parent.id.as_str(),
        owner: parent.owner.as_str(),
    };
    let (provenance, owned) = plan_removal_request(
        workspace.status,
        lease.op_kind,
        workspace_scope,
        || super::support::workspace_mutation_provenance(workspace, parent, originating_fence),
        || {
            children
                .iter()
                .map(|child| {
                    (
                        child.id.as_str(),
                        RemovalChildScope {
                            workspace_id: child.workspace_id.as_str(),
                            sandbox_id: child.sandbox_id.as_str(),
                            owner: child.owner.as_str(),
                        },
                    )
                })
                .collect()
        },
    )
    .map_err(|error| match error {
        RemovalRequestError::Ineligible => SandboxStoreError::Conflict,
        RemovalRequestError::Provenance(error) => error,
        RemovalRequestError::ChildInventory => {
            SandboxStoreError::Corrupt("Workspace removal child inventory is inconsistent".into())
        }
    })?;
    let request = RemoveWorkspacePayload {
        rt_op_id: lease
            .effect_keys(workspace.id.as_str())
            .supervisor_operation_key("remove-workspace")
            .to_string(),
        workspace_id: workspace.id.to_string(),
        name: workspace.name.clone(),
        agent_slots: owned
            .into_iter()
            .map(|(id, _)| AgentSlot(id.to_string()))
            .collect(),
    };
    Ok(RemoveWorkspaceRequest::new_v4(
        lease.op_fence,
        request,
        provenance,
    ))
}

#[cfg(test)]
pub(super) fn validate_removal_receipt(
    request: &RemoveWorkspaceRequest,
    response: &RemoveWorkspaceResponse,
) -> Result<(), SandboxStoreError> {
    // The supervisor returns this typed receipt only after it proves child
    // process finality and isolates the exact Workspace incarnation.
    use cma_operation_runner::fenced_timeout::remove_workspace_rules::{
        removal_reply, RemovalReply, RemovalReplyAction,
    };

    match removal_reply::<_, ()>(
        request.request_identity(),
        RemovalReply::Receipt(response.reply_evidence()),
    ) {
        RemovalReplyAction::Publish => Ok(()),
        RemovalReplyAction::Conflict | RemovalReplyAction::TryOffline(()) => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::RemoveWorkspaceReceipt;

    #[test]
    fn removal_receipt_must_match_the_claimed_operation_and_incarnation() {
        let request = RemoveWorkspaceRequest::new(
            12,
            RemoveWorkspacePayload {
                rt_op_id: "workspace-op".into(),
                workspace_id: "wks_test".into(),
                name: "project".into(),
                agent_slots: vec![],
            },
        );
        let receipt = RemoveWorkspaceResponse::new(
            request.authority_fence,
            RemoveWorkspaceReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                workspace_id: request.request.workspace_id.clone(),
            },
        );
        assert_eq!(validate_removal_receipt(&request, &receipt), Ok(()));
        let mutations: [fn(&mut RemoveWorkspaceResponse); 3] = [
            |r| r.authority_fence -= 1,
            |r| r.receipt.rt_op_id = "other-op".into(),
            |r| r.receipt.workspace_id = "wks_other".into(),
        ];
        for mutate in mutations {
            let mut changed = receipt.clone();
            mutate(&mut changed);
            assert_eq!(
                validate_removal_receipt(&request, &changed),
                Err(SandboxStoreError::Conflict)
            );
        }
    }
}

#[cfg(test)]
mod removal_fixture {
    use super::*;
    use crate::sandbox::workspace_worker::{WorkspaceWorkerConfig, WorkspaceWorkerDependencies};
    use layer3_adapter::wire::v4::{InitializeWorkspaceRequest, InitializeWorkspaceResponse};
    use layer3_adapter::{
        AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
        InspectionAdmission, ResourceReading, RuntimeAdoptionRequest, RuntimeHandle,
        RuntimeInspection, RuntimeObservation, SandboxAdapter, SandboxSpec,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    pub(crate) type RemovalRequests = Arc<Mutex<Vec<RemoveWorkspaceRequest>>>;

    struct RecordingAdapter {
        adapter: Arc<dyn SandboxAdapter>,
        removals: RemovalRequests,
        lose_reply: AtomicBool,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for RecordingAdapter {
        fn capabilities(&self) -> AdapterCapabilities {
            self.adapter.capabilities()
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("Workspace worker provisioned a runtime")
        }

        async fn runtime_inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
            self.adapter.runtime_inventory().await
        }

        async fn inspect_runtime_after(
            &self,
            request: &RuntimeAdoptionRequest,
            admission: &InspectionAdmission,
        ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
            self.adapter.inspect_runtime_after(request, admission).await
        }

        async fn initialize_workspace(
            &self,
            runtime: &RuntimeHandle,
            request: &InitializeWorkspaceRequest,
        ) -> layer3_adapter::Result<InitializeWorkspaceResponse> {
            self.adapter.initialize_workspace(runtime, request).await
        }

        async fn remove_workspace(
            &self,
            runtime: &RuntimeHandle,
            request: &RemoveWorkspaceRequest,
        ) -> layer3_adapter::Result<RemoveWorkspaceResponse> {
            self.removals.lock().unwrap().push(request.clone());
            let response = self.adapter.remove_workspace(runtime, request).await?;
            if self.lose_reply.swap(false, Ordering::Relaxed) {
                return Err(AdapterError::Unavailable(
                    "RemoveWorkspace acknowledgement was lost".into(),
                ));
            }
            Ok(response)
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            _retained_settings: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<ConversationChannel> {
            panic!("Workspace worker reconnected an Agent")
        }

        async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
            panic!("Workspace worker sampled runtime resources")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("Workspace worker tore down the runtime")
        }
    }

    impl WorkspaceWorker {
        pub(crate) fn new_recording_removals(
            dependencies: WorkspaceWorkerDependencies,
            config: WorkspaceWorkerConfig,
            removals: RemovalRequests,
        ) -> Arc<Self> {
            Self::new_recording_removals_with_reply_loss(dependencies, config, removals, false)
        }

        pub(crate) fn new_recording_removals_with_reply_loss(
            mut dependencies: WorkspaceWorkerDependencies,
            config: WorkspaceWorkerConfig,
            removals: RemovalRequests,
            lose_reply: bool,
        ) -> Arc<Self> {
            dependencies.adapter = Arc::new(RecordingAdapter {
                adapter: dependencies.adapter,
                removals,
                lose_reply: AtomicBool::new(lose_reply),
            });
            Self::new(dependencies, config)
        }
    }
}

struct WorkspaceRemoval<'a> {
    worker: &'a WorkspaceWorker,
    workspace: Workspace,
    now: SystemTime,
}

impl WorkspaceWorker {
    // formal: blocked — The Runner owns removal choice and effect order through the typed port. | Typed asynchronous RemoveWorkspace port | The Runner sequences every read, sample, wait, send and publication through this port. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    pub(super) async fn remove(
        &self,
        workspace: Workspace,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        run_remove_workspace(&WorkspaceRemoval {
            worker: self,
            workspace,
            now,
        })
        .await
    }
}

impl RemoveWorkspacePort for WorkspaceRemoval<'_> {
    type Parent = Sandbox;
    type Children = Vec<Agent>;
    type Runtime = (Sandbox, layer3_adapter::RuntimeHandle);
    type Owner = super::owner::SandboxOwnerAuthority;
    type InspectionError = WorkerFailure;
    type ReceiveError = AdapterError;
    type Error = SandboxStoreError;

    // formal: no decision — Borrow the owner of the unchanged claimed Workspace.
    fn workspace_owner(&self) -> &str {
        self.workspace.owner.as_str()
    }

    // formal: blocked — Read the parent identified by the claimed Workspace. | Sandbox store read | Pass the claimed Workspace parent ID and forward its exact read result. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn read_parent(&self) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .get_sandbox(&self.workspace.sandbox_id)
            .await
    }

    // formal: blocked — Read the existing aggregate archive gate and project the parent fields for removal_parent_action. | Sandbox aggregate observation | Project the current owner, status, capture and pending retirement archive for the Runner rule. | sandbox::agent_worker_tests::retired_runtime_tests::retired_sandbox_workspace_removal_requires_provider_absence_and_finishes_pending_work
    fn parent_fields<'a>(&self, parent: &'a Sandbox) -> RemovalParent<'a> {
        RemovalParent {
            status: parent.status,
            owner: parent.owner.as_str(),
            capturing: parent.lifecycle.checkpoint_capture.is_some(),
            archive_pending: parent.retirement_archive_pending(),
        }
    }

    // formal: blocked — Read task-local custody and compare the parent witnessed at admission. | Task-local custody witness | Read WorkAuthority before the shared parent fold and preserve a failed read as its own observation. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    fn parent_authority(&self, parent: &Sandbox) -> RemovalAuthority {
        let observed = WorkAuthority::current().map(|authorities| {
            let originals: Vec<_> = authorities
                .iter()
                .map(|authority| authority.parent().map(super::parent_authority))
                .collect();
            workspace_parent_authority_fold(&originals, super::parent_authority(parent))
        });
        removal_authority_observation(observed)
    }

    // formal: blocked — Execute guarded offline settlement for the claimed Workspace. | Guarded store transaction | Forward the claimed Workspace and original observation time and await the store outcome. | sandbox::agent_worker_tests::retired_runtime_tests::retired_sandbox_workspace_removal_requires_provider_absence_and_finishes_pending_work
    async fn settle_offline(&self) -> Result<bool, SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .settle_offline_workspace_work(&self.workspace, rfc3339_at(self.now))
            .await
    }

    // formal: blocked — Read and carry the numbered operation and original effect fence from the store. | Numbered claim read | Forward the exact persisted numbered lease and its effect origin. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn read_claim(&self) -> Result<RemovalClaim, SandboxStoreError> {
        let (lease, originating_fence) = self
            .worker
            .dependencies
            .store
            .workspace_operation(&self.workspace)
            .await?;
        Ok(RemovalClaim {
            lease,
            originating_fence,
        })
    }

    // formal: blocked — Read the existing SystemTime budget with its original conversion and equality behavior. | SystemTime sample | The Runner selects when to sample and interprets the resulting forward budget. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    fn sample_budget(&self, claim: &RemovalClaim) -> Option<Duration> {
        super::support::workspace_effect_budget(&claim.lease).ok()
    }

    // formal: blocked — Advance children under the exact parent, claim and existing captured time. | Guarded child settlement | Pass the original Workspace claim, observed Sandbox, numbered lease and captured time to the store. | sandbox::agent_worker_tests::workspace_removal_tests::cascade_regression_tests::child_finality::active_workspace_removal_worker_rejects_child_delete_drift
    async fn advance_children(
        &self,
        parent: &Sandbox,
        claim: &RemovalClaim,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .advance_workspace_removal_children(
                &self.workspace,
                parent,
                &claim.lease,
                &rfc3339_at(self.now),
            )
            .await
    }

    // formal: blocked — Inspect the bound runtime through the shared Workspace authority path. | Runtime inspection | Forward the shared inspection result from the claimed Workspace to the Runner. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn inspect(&self) -> Result<Self::Runtime, WorkerFailure> {
        self.worker.runtime(&self.workspace).await
    }

    // formal: blocked — Use the exact inspected parent and child snapshot when resolving shared provenance and building the ordered request. | Observed runtime and wire request | Send the exact inspected Sandbox, numbered claim and observed children to the request planner. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    fn request(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
        children: &Vec<Agent>,
    ) -> Result<RemoveWorkspaceRequest, SandboxStoreError> {
        removal_request(
            &self.workspace,
            &runtime.0,
            &claim.lease,
            claim.originating_fence,
            children,
        )
    }

    // formal: blocked — Confirm the owner of this exact observed runtime. | Runtime owner lookup | Resolve the owner of the runtime selected by inspection. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn confirm_owner(&self, runtime: &Self::Runtime) -> Option<Self::Owner> {
        self.worker.sandbox_owner(&runtime.0, &runtime.1).await
    }

    // formal: blocked — Pin the same runtime and child snapshot used by the request. | Guarded effect-target write | Pass the same observed runtime parent, claim and children from the request to the store. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn pin_target(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
        children: &Vec<Agent>,
    ) -> Result<(), SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .pin_workspace_effect_target(&self.workspace, &claim.lease, &runtime.0, children)
            .await
    }

    // formal: blocked — Recheck task-local authority after the target is pinned. | Task-local custody read | Propagate the authority result immediately before the Runner continues. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    fn check_work_authority(&self) -> Result<(), SandboxStoreError> {
        WorkAuthority::current().map(|_| ())
    }

    // formal: blocked — Await the exact request behind the owner's lease and the selected timeout. | Adapter send and timeout | The Runner supplies the forward budget or rollback duration and interprets the typed response. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn send(
        &self,
        owner: Self::Owner,
        runtime: &Self::Runtime,
        request: &RemoveWorkspaceRequest,
        budget: Duration,
    ) -> RemovalResponse<AdapterError> {
        let reply = tokio::time::timeout(budget, async {
            owner
                .send(
                    &runtime.1,
                    self.worker
                        .dependencies
                        .adapter
                        .remove_workspace(&runtime.1, request),
                )
                .await
                .unwrap_or_else(|| Err(super::owner::owner_lease_passed()))
        })
        .await;
        match reply {
            Ok(Ok(reply)) => RemovalResponse::Receipt(reply),
            Ok(Err(AdapterError::StaleFence { .. })) => RemovalResponse::StaleFence,
            Ok(Err(error)) => RemovalResponse::Unavailable(error),
            Err(_) => RemovalResponse::Unavailable(AdapterError::Unavailable(
                "Workspace removal deadline elapsed with process finality unconfirmed".into(),
            )),
        }
    }

    // formal: blocked — Execute the existing guarded phase-fencing write. | Guarded phase write | Use the original claim and observed numbered lease in the existing expiry write. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn fence_expired(&self, claim: &RemovalClaim) -> Result<(), SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .fence_expired_workspace_effect(&self.workspace, &claim.lease)
            .await
    }

    // formal: blocked — Schedule the next child pass using the existing pending delay. | Guarded retry write | Schedule the existing pending delay with the original Workspace claim. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::workspace_removal_settles_active_turn_once_and_preserves_replay_after_deletion
    async fn reschedule_pending(&self) -> Result<(), SandboxStoreError> {
        self.worker
            .reschedule(
                self.workspace.clone(),
                self.now + self.worker.config.pending_delay(),
            )
            .await
    }

    // formal: blocked — Translate each typed retry into its existing diagnostic and guarded retry write. | Retry diagnostic and store write | Convert the chosen typed retry to its existing error and persist its wake time. | sandbox::agent_worker_tests::workspace_removal_tests::settlement_tests::removal_reply_loss::workspace_removal_replays_a_lost_reply_after_the_deadline
    async fn retry(
        &self,
        reason: RemovalRetry<WorkerFailure, AdapterError>,
    ) -> Result<(), SandboxStoreError> {
        let failure = match reason {
            RemovalRetry::AuthorityExpired => {
                WorkerFailure::retryable("Workspace work authority expired")
            }
            RemovalRetry::ParentChanged => {
                WorkerFailure::retryable("Workspace parent runtime authority changed")
            }
            RemovalRetry::OfflineChildrenPending => {
                WorkerFailure::retryable("paused Workspace child settlement is pending")
            }
            RemovalRetry::RuntimeUnavailable => {
                WorkerFailure::retryable("sandbox runtime is not ready")
            }
            RemovalRetry::WaitingForChildren => {
                WorkerFailure::retryable("Workspace removal is waiting for child settlement")
            }
            RemovalRetry::Inspection(error) => error,
            RemovalRetry::OwnerUnconfirmed => super::owner::custody_unconfirmed(),
            RemovalRetry::FinalityPending => {
                WorkerFailure::retryable("Workspace removal requires finality confirmation")
            }
            RemovalRetry::Unavailable(error) => {
                tracing::warn!(workspace_id = %self.workspace.id, %error, "Workspace removal receipt was unavailable");
                WorkerFailure::retryable("Workspace removal receipt is unavailable")
            }
        };
        self.worker
            .handle_failure(self.workspace.clone(), failure, self.now)
            .await
    }

    // formal: blocked — Publish with the original Workspace, observed runtime parent and exact numbered lease, using a fresh timestamp. | Guarded terminal publication | Write under the original Workspace, runtime parent and numbered lease after sampling publication time. | sandbox::agent_worker_tests::sdk_conformance_tests::task_home_tests::restart::workspace_removal::workspace_removal_settles_active_turn_and_preserves_single_terminal_event_on_replay
    async fn publish(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
    ) -> Result<(), SandboxStoreError> {
        self.worker
            .dependencies
            .store
            .publish_workspace_removal(
                &self.workspace,
                &runtime.0,
                &claim.lease,
                &rfc3339_at(SystemTime::now()),
            )
            .await
            .map(|_| ())
    }

    // formal: no decision — Emit the existing success observation after settlement.
    fn finished(&self) {
        Operation::workspace_finished(&self.workspace, End::Succeeded);
    }

    // formal: no decision — Return the existing missing parent refusal.
    fn missing_parent(&self) -> SandboxStoreError {
        SandboxStoreError::NotFound
    }

    // formal: no decision — Return the existing changed authority refusal.
    fn conflict(&self) -> SandboxStoreError {
        SandboxStoreError::Conflict
    }
}

#[cfg(test)]
#[path = "paused_delete_audit_tests.rs"]
mod paused_delete_audit_tests;
