use std::sync::Mutex;

use super::*;
use crate::sandbox::workspace_worker::{WorkspaceWorker, WorkspaceWorkerDependencies};
use layer2_core::sandbox::store::{SandboxEventStore, WorkspaceStore, WorkspaceWorkerStore};
use layer2_core::sandbox::{
    CreateWorkspace, RuntimeBinding, SandboxEventKind, SandboxHome, Workspace, WorkspaceService,
    WorkspaceStatus,
};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, CredentialPlan,
    InitializeWorkspaceRequest, MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    AdapterError, RuntimeCredential, RuntimeObservation, RuntimeProvisionRequest,
    WorkspaceSource as RuntimeWorkspaceSource,
};

#[derive(Clone, Copy)]
enum PausePoint {
    BeforeDispatch,
    BeforeReply,
}

struct PreparedWorkspace {
    workspace: Workspace,
    parent: Sandbox,
    homes: Arc<home_tests::Homes>,
    now: SystemTime,
}

impl PreparedWorkspace {
    fn assert_runtime(&self, request: &InitializeWorkspaceRequest) {
        let binding = self.parent.runtime.as_ref().unwrap();
        let home_identity = self
            .parent
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        let runtime = &request.provenance.as_ref().unwrap().runtime;
        assert_eq!(runtime.sandbox_id, self.parent.id.as_str());
        assert_eq!(runtime.generation, binding.provision_generation.unwrap());
        assert_eq!(runtime.boot_id, binding.boot_id.as_deref().unwrap());
        assert_eq!(runtime.home_identity, home_identity);
    }
}

#[derive(Default)]
struct PreparationProbe {
    backend: InMemoryHostedBackend,
    requests: Arc<Mutex<Vec<InitializeWorkspaceRequest>>>,
    blocked_dispatch: Mutex<Option<(RuntimeHandle, InitializeWorkspaceRequest)>>,
    pause: Option<PausePoint>,
    entered: Notify,
    release: Notify,
}

impl PreparationProbe {
    async fn wait_for_release(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }
}

#[async_trait::async_trait]
impl HostedBackend for PreparationProbe {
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
        let HostedMutation::InitializeWorkspace(initialize) = request else {
            return self.backend.exchange_mutation(handle, request).await;
        };
        if matches!(self.pause, Some(PausePoint::BeforeDispatch)) {
            *self.blocked_dispatch.lock().unwrap() = Some((handle.clone(), initialize.clone()));
            self.wait_for_release().await;
        }
        self.requests.lock().unwrap().push(initialize.clone());
        let result = self.backend.exchange_mutation(handle, request).await;
        if matches!(self.pause, Some(PausePoint::BeforeReply)) {
            self.wait_for_release().await;
        }
        result
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

#[tokio::test(start_paused = true)]
async fn composed_workspace_renews_while_preparation_response_is_pending() {
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let fixture = prepare_workspace(&h).await;
    let workspace = &fixture.workspace;
    let now = fixture.now;
    let probe = Arc::new(PreparationProbe {
        backend: h.backend.clone(),
        pause: Some(PausePoint::BeforeReply),
        ..PreparationProbe::default()
    });
    let worker = workspace_worker(&h, "renewed-child", probe.clone(), fixture.homes.clone());
    let id = workspace.id.clone();
    let running = tokio::spawn(async move { worker.run_one(&id, now).await });
    tokio::time::timeout(Duration::from_secs(5), probe.entered.notified())
        .await
        .expect("workspace initializer did not reach the reply boundary");
    let claimed = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let (initial_operation, origin_fence) = h.store.workspace_operation(&claimed).await.unwrap();
    let initial = claimed.work.lease.as_ref().unwrap();
    for _ in 0..7 {
        tokio::time::advance(Duration::from_secs(3)).await;
        tokio::task::yield_now().await;
    }
    let renewed = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let (extended_operation, extended_origin) =
        h.store.workspace_operation(&renewed).await.unwrap();
    let extended = renewed.work.lease.as_ref().unwrap();
    assert_eq!(
        (&extended.holder, extended.fence),
        (&initial.holder, initial.fence)
    );
    assert!(extended.expires_at > rfc3339_at(now + Duration::from_secs(21)));
    assert_eq!(extended_operation.op_id, initial_operation.op_id);
    assert_eq!(extended_operation.op_fence, initial_operation.op_fence);
    assert_eq!(
        extended_operation.owner_member,
        initial_operation.owner_member
    );
    assert_eq!(
        extended_operation.deadline_at_ms,
        initial_operation.deadline_at_ms
    );
    assert_eq!(extended_origin, origin_fence);
    assert!(extended_operation.lease_until_ms > initial_operation.lease_until_ms);
    assert!(h
        .store
        .claim_workspace_work(
            &workspace.id,
            "survivor",
            rfc3339_at(now + Duration::from_secs(21)),
            rfc3339_at(now + Duration::from_secs(36))
        )
        .await
        .unwrap()
        .is_none());
    probe.release.notify_one();
    assert_eq!(running.await.unwrap(), Ok(true));
    let finished = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(finished.status, WorkspaceStatus::Ready);
    assert!(finished.work.lease.is_none());
    let requests = probe.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].request.workspace.workspace_id,
        workspace.id.as_str()
    );
    assert_eq!(requests[0].authority_fence, initial_operation.op_fence);
    assert_eq!(
        requests[0].provenance.as_ref().unwrap().originating_fence,
        origin_fence
    );
    fixture.assert_runtime(&requests[0]);
}

#[tokio::test(start_paused = true)]
async fn two_instance_workspace_owner_abort_is_taken_over_after_fifteen_seconds_once() {
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let fixture = prepare_workspace(&h).await;
    let workspace = &fixture.workspace;
    let now = fixture.now;
    let probe = Arc::new(PreparationProbe {
        backend: h.backend.clone(),
        pause: Some(PausePoint::BeforeDispatch),
        ..PreparationProbe::default()
    });
    let owner = workspace_worker(&h, "owner-a", probe.clone(), fixture.homes.clone());
    let successor_probe = Arc::new(PreparationProbe {
        backend: h.backend.clone(),
        requests: probe.requests.clone(),
        pause: Some(PausePoint::BeforeReply),
        ..PreparationProbe::default()
    });
    let successor = workspace_worker(
        &h,
        "owner-b",
        successor_probe.clone(),
        fixture.homes.clone(),
    );
    let id = workspace.id.clone();
    let owner_task = tokio::spawn(async move { owner.run_one(&id, now).await });
    tokio::time::timeout(Duration::from_secs(5), probe.entered.notified())
        .await
        .expect("workspace initializer did not reach the dispatch boundary");
    let (handle, original) = probe.blocked_dispatch.lock().unwrap().take().unwrap();
    fixture.assert_runtime(&original);
    let first_claim = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let (admitted, originating_fence) = h.store.workspace_operation(&first_claim).await.unwrap();
    assert_eq!(original.authority_fence, admitted.op_fence);
    let fault_at = tokio::time::Instant::now();
    owner_task.abort();
    assert!(owner_task.await.unwrap_err().is_cancelled());
    tokio::time::advance(Duration::from_secs(WORK_LEASE_SECONDS)).await;
    tokio::task::yield_now().await;
    let takeover = now + Duration::from_secs(WORK_LEASE_SECONDS);
    let successor_task = tokio::spawn({
        let worker = successor.clone();
        let id = workspace.id.clone();
        async move { worker.run_one(&id, takeover).await }
    });
    tokio::time::timeout(Duration::from_secs(5), successor_probe.entered.notified())
        .await
        .expect("successor did not reach the reply boundary");
    let takeover_at = tokio::time::Instant::now();
    assert!(takeover_at - fault_at <= Duration::from_secs(WORK_LEASE_SECONDS));
    let claimed = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(claimed.status, WorkspaceStatus::Preparing);
    let (current, origin_after_takeover) = h.store.workspace_operation(&claimed).await.unwrap();
    assert_eq!(current.owner_member, "owner-b");
    assert_eq!(current.op_id, admitted.op_id);
    assert_eq!(current.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(origin_after_takeover, originating_fence);
    assert_eq!(
        h.store.workspace_operation(&first_claim).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        h.backend.initialize_workspace(&handle, &original).await,
        Err(AdapterError::StaleFence {
            current_fence: current.op_fence,
        })
    );
    successor_probe.release.notify_one();
    assert_eq!(successor_task.await.unwrap(), Ok(true));
    let ready = successor
        .run_until_ready(&workspace.id, takeover)
        .await
        .unwrap()
        .workspace;
    assert_eq!(ready.id, workspace.id);
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert!(ready.work.lease.is_none());
    assert!(!successor.run_one(&workspace.id, takeover).await.unwrap());
    {
        let requests = probe.requests.lock().unwrap();
        let [initialized] = requests.as_slice() else {
            panic!("expected exactly one Workspace initialization");
        };
        assert_eq!(
            initialized.request.workspace.workspace_id,
            workspace.id.as_str()
        );
        assert_eq!(initialized.request, original.request);
        assert_eq!(initialized.provenance, original.provenance);
        assert_eq!(initialized.authority_fence, current.op_fence);
        assert!(initialized.authority_fence > original.authority_fence);
    }
    let events = h
        .store
        .sandbox_events(&workspace.sandbox_id, 0, 50)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceReady { workspace_id, .. } if workspace_id == &workspace.id))
            .count(),
        1
    );
}

async fn prepare_workspace(h: &Harness) -> PreparedWorkspace {
    let homes = home_tests::Homes::new(h);
    let parent = ready_workspace_parent(h, homes.clone()).await;
    let profiles = Arc::new(InMemoryProfileStore::default());
    let profile = seed_workspace_profile(&profiles, 0).await;
    let service = WorkspaceService::new(h.store.clone(), profiles);
    let mut workspace = service
        .create(
            &caller("owner", [Capability::UseOwnSandboxes]),
            &parent.id,
            CreateWorkspace {
                profile,
                confirmed_digest: None,
            },
        )
        .await
        .unwrap();
    let revision = workspace.revision;
    workspace.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
    workspace.revision += 1;
    h.store
        .save_workspace(revision, workspace.clone())
        .await
        .unwrap();
    let now = SystemTime::now().max(start_time(&parent));
    PreparedWorkspace {
        workspace,
        parent,
        homes,
        now,
    }
}

async fn ready_workspace_parent(h: &Harness, homes: Arc<home_tests::Homes>) -> Sandbox {
    let mut parent = h.create().await;
    let now = start_time(&parent);
    let at = rfc3339_at(now);
    let adapter = home_tests::adapter(h, homes);
    let mut reserved = SandboxHome::reserve(&parent.id, home_tests::home_policy()).unwrap();
    let revision = parent.revision;
    parent.lifecycle.home = Some(Box::new(reserved.clone()));
    parent.revision += 1;
    h.store
        .save_sandbox(revision, parent.clone())
        .await
        .unwrap();

    let home_store = adapter.home_volumes().unwrap();
    let receipt = home_store.prepare(&reserved.request).await.unwrap();
    reserved.bind(receipt).unwrap();
    let revision = parent.revision;
    parent.lifecycle.home = Some(Box::new(reserved));
    parent.revision += 1;
    h.store
        .save_sandbox(revision, parent.clone())
        .await
        .unwrap();

    let spec = crate::sandbox::runtime_mapping::sandbox_spec(&parent, "test").unwrap();
    let handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec))
        .await
        .unwrap();
    let status = adapter.runtime_status(&handle).await.unwrap();
    let credential = h.credentials.issue(&parent, 1, now).await.unwrap();
    let effect = layer2_core::DeterministicKeyTree::new(parent.id.as_str(), "workspace-parent", 1)
        .supervisor_operation_key("bootstrap_runtime");
    adapter
        .bootstrap_runtime(
            &handle,
            &BootstrapRuntimeRequest::new_v4(
                1,
                BootstrapRuntimePayload {
                    rt_op_id: effect.to_string(),
                    credential: CredentialPlan {
                        value: RuntimeCredential::new(credential.value.expose()),
                        custody_generation: Some(credential.authority.generation),
                        github_route: None,
                    },
                    install: CommandPlan {
                        commands: Vec::new(),
                        timeout_seconds: 10,
                        total_timeout_seconds: 10,
                        output_limit_bytes: 1024,
                    },
                    default_workspace: WorkspacePlan {
                        workspace_id: layer2_core::WorkspaceId::generate().to_string(),
                        name: "default-workspace".into(),
                        source: RuntimeWorkspaceSource::Init,
                        clone_depth: 1,
                        repository_connection_id: None,
                    },
                },
                MutationProvenance {
                    originating_fence: 1,
                    runtime: RuntimeIdentity {
                        sandbox_id: status.sandbox_id,
                        generation: status.generation,
                        home_identity: status.home_identity,
                        boot_id: status.boot_id.clone(),
                    },
                    workspace_id: None,
                },
            ),
        )
        .await
        .unwrap();

    let revision = parent.revision;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: handle.0,
        runtime_version: runtime_image(),
        provision_generation: Some(status.generation),
        boot_id: Some(status.boot_id),
        bound_at: at.clone(),
    });
    parent.lifecycle.runtime_generation_high_water = status.generation;
    parent.credential.key_generation = credential.authority.generation;
    parent.credential.current = Some(credential.authority);
    parent.credential.delivered = true;
    parent.hydrate_operation_lease(None);
    parent.work.ready_at = at.clone();
    parent.transition(SandboxStatus::Active, at, None).unwrap();
    parent.validate().unwrap();
    h.store
        .save_sandbox(revision, parent.clone())
        .await
        .unwrap();
    let stored = h.stored(&parent.id).await;
    assert_eq!(stored, parent);
    stored
}

fn workspace_worker(
    h: &Harness,
    holder: &str,
    probe: Arc<PreparationProbe>,
    homes: Arc<home_tests::Homes>,
) -> Arc<WorkspaceWorker> {
    let adapter = CodexAdapter::new(probe, CodexSandboxSpec::default()).with_home_volumes(homes);
    WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: h.store.clone(),
            adapter: Arc::new(adapter),
        },
        WorkspaceWorkerConfig::new(holder, "test")
            .with_execution(Default::default())
            .with_replicas(true),
    )
}
