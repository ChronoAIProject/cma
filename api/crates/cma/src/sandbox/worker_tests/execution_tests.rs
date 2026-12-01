use super::*;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxTransaction, SandboxTransactionStore, WorkspaceStore};
use layer2_core::sandbox::{
    CreateWorkspace, ProvisioningExecution, WorkspaceService, WorkspaceStatus,
};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::RuntimeObservation;

#[derive(Clone)]
struct LoseMutationReply {
    inner: InMemoryHostedBackend,
    pending: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl HostedBackend for LoseMutationReply {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.inner.inventory().await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        let operation_id = match request {
            HostedMutation::Bootstrap(request) => Some(&request.request.rt_op_id),
            HostedMutation::InitializeWorkspace(request) => Some(&request.request.rt_op_id),
            _ => None,
        };
        if let Some(id) = operation_id.filter(|_| self.pending.swap(false, Ordering::SeqCst)) {
            self.inner.lose_next_lifecycle_response(handle, id);
        }
        self.inner.exchange_mutation(handle, request).await
    }
}

fn lose_mutation_reply(harness: &mut Harness) -> Arc<AtomicBool> {
    let pending = Arc::new(AtomicBool::new(false));
    let backend = LoseMutationReply {
        inner: harness.backend.clone(),
        pending: pending.clone(),
    };
    harness.adapter = Arc::new(CodexAdapter::with_backend(
        backend,
        CodexSandboxSpec::default(),
    ));
    pending
}

fn custom_execution() -> ProvisioningExecution {
    ProvisioningExecution {
        command_timeout_seconds: 20,
        total_timeout_seconds: 30,
        clone_depth: 2,
    }
}

#[tokio::test]
async fn pending_bootstrap_replays_the_persisted_policy_after_deployment_changes() {
    let mut harness = Harness::new(vec!["true".into()], 0, Duration::from_secs(60)).await;
    harness.backend.record_credential_requests();
    let lose_reply = lose_mutation_reply(&mut harness);
    let created = harness.create().await;
    let now = start_time(&created);
    let original = harness.worker_with_execution(
        "original",
        harness.credentials.clone(),
        Duration::from_secs(60),
        Arc::new(harness.policy.clone()),
        custom_execution(),
    );
    lose_reply.store(true, Ordering::SeqCst);
    original.run_one(&created.id, now).await.unwrap();
    let pending = harness.stored(&created.id).await;
    assert_eq!(pending.status, SandboxStatus::Provisioning);
    let pending_lease = pending.operation_lease().unwrap();
    assert_eq!(pending_lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(pending_lease.phase, OpExecPhase::Executing);
    assert_eq!(pending.work.execution, Some(custom_execution()));
    let restarted = harness.worker_with_execution(
        "replacement",
        harness.credentials.clone(),
        Duration::from_secs(60),
        Arc::new(harness.policy.clone()),
        ProvisioningExecution::default(),
    );
    restarted
        .run_one(&created.id, now + Duration::from_secs(6))
        .await
        .unwrap();
    let requests = harness.backend.bootstrap_requests();
    let [(first_handle, first), (retry_handle, retry)] = requests.as_slice() else {
        panic!("expected a bootstrap and its replay");
    };
    assert_eq!(first_handle, retry_handle);
    assert_eq!(first.request, retry.request);
    assert_eq!(first.provenance, retry.provenance);
    assert!(retry.authority_fence >= first.authority_fence);
    assert_eq!(
        first.provenance.as_ref().unwrap().originating_fence,
        pending_lease.originating_fence()
    );
    assert_eq!(retry.request.install.timeout_seconds, 20);
    assert_eq!(retry.request.install.total_timeout_seconds, 30);
    let current = harness.stored(&created.id).await;
    assert_eq!(current.status, SandboxStatus::Active);
    let completed = current.operation_lease().unwrap();
    assert_eq!(completed.op_id, pending_lease.op_id);
    assert_eq!(
        completed.originating_fence(),
        pending_lease.originating_fence()
    );
    assert_eq!(retry.authority_fence, completed.op_fence);
    let mut changed = current.clone();
    changed.revision += 1;
    changed.work.execution = None;
    assert_eq!(
        harness
            .store
            .save_sandbox(current.revision, changed.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        harness
            .store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: current.revision,
                sandbox: Box::new(changed),
                event_at: rfc3339_at(now),
                event: SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active,
                }
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
}

#[tokio::test]
async fn workspace_clone_and_setup_replay_the_first_persisted_policy() {
    let mut harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    harness.drive_active(&created.id, now).await;
    let lose_reply = lose_mutation_reply(&mut harness);
    harness.backend.record_workspace_recovery_requests();
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = seed_workspace_profile(&profiles, 0).await;
    let service = WorkspaceService::new(harness.store.clone(), profiles);
    let workspace = service
        .create(
            &caller("owner", [Capability::UseOwnSandboxes]),
            &created.id,
            CreateWorkspace {
                profile: reference,
                confirmed_digest: None,
            },
        )
        .await
        .unwrap();
    let worker = |execution| {
        WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: harness.store.clone(),
                adapter: harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("workspace", "test").with_execution(execution),
        )
    };
    let original = worker(custom_execution());
    lose_reply.store(true, Ordering::SeqCst);
    original.run_one(&workspace.id, now).await.unwrap();
    let replacement = worker(ProvisioningExecution::default());
    replacement
        .run_one(&workspace.id, now + Duration::from_secs(31))
        .await
        .unwrap();
    replacement
        .run_one(&workspace.id, now + Duration::from_secs(31))
        .await
        .unwrap();
    let requests = harness.backend.workspace_recovery_requests();
    let [(first_handle, HostedMutation::InitializeWorkspace(first)), (retry_handle, HostedMutation::InitializeWorkspace(retry))] =
        requests.as_slice()
    else {
        panic!("expected a Workspace initialization and its replay");
    };
    assert_eq!(first_handle, retry_handle);
    assert_eq!(first.request, retry.request);
    assert_eq!(first.provenance, retry.provenance);
    assert!(retry.authority_fence >= first.authority_fence);
    assert_eq!(retry.request.workspace.clone_depth, 2);
    assert_eq!(retry.request.setup.timeout_seconds, 20);
    assert_eq!(retry.request.setup.total_timeout_seconds, 30);
    let current = harness
        .store
        .get_workspace(&workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.status, WorkspaceStatus::Ready);
    assert!(current.work.lease.is_none());
    assert_eq!(current.work.execution, Some(custom_execution()));
    let mut changed = current.clone();
    changed.revision += 1;
    changed.work.execution = Some(ProvisioningExecution::default());
    assert_eq!(
        harness
            .store
            .save_workspace(current.revision, changed.clone())
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        harness
            .store
            .commit(SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime: None,
                expected_revision: current.revision,
                workspace: Box::new(changed),
                event_at: rfc3339_at(now),
                event: SandboxEventKind::WorkspaceRemoved {
                    workspace_id: workspace.id
                }
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn execution_policy_is_bounded_and_cannot_be_replaced_or_erased() {
    let policy = custom_execution();
    assert!(policy.validate().is_ok());
    assert!(ProvisioningExecution::validate_successor(None, Some(policy)).is_ok());
    assert!(ProvisioningExecution::validate_successor(Some(policy), Some(policy)).is_ok());
    assert!(ProvisioningExecution::validate_successor(Some(policy), None).is_err());
    for invalid in [
        ProvisioningExecution {
            command_timeout_seconds: 0,
            ..policy
        },
        ProvisioningExecution {
            total_timeout_seconds: 1,
            ..policy
        },
        ProvisioningExecution {
            clone_depth: 0,
            ..policy
        },
    ] {
        assert!(ProvisioningExecution::validate_successor(None, Some(invalid)).is_err());
    }
}
