use super::*;
use crate::sandbox::workspace_worker::{
    DurableProfileWorkspaceProvisioner, WorkspaceWorker, WorkspaceWorkerConfig,
    WorkspaceWorkerDependencies,
};
use layer2_core::sandbox::store::{WorkspaceStore as _, WorkspaceWorkerStore as _};
use layer2_core::sandbox::{SandboxHome, WorkspaceService, WorkspaceStatus};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    AdapterError, HomeVolumeStore as _, RuntimeContractMismatch, RuntimeObservation,
};

#[derive(Clone, Copy, Debug)]
enum AuthorityChange {
    Credential,
    Status,
    RuntimeMissing,
    Generation,
    WorkspaceLease,
}

struct AdoptionProbe {
    backend: InMemoryHostedBackend,
    store: Arc<InMemorySandboxStore>,
    sandbox_id: SandboxId,
    events: ActionLog,
    rejection: Mutex<Option<AdapterError>>,
    after_initialize: Mutex<Option<AuthorityChange>>,
}

impl AdoptionProbe {
    async fn change_authority(&self, change: AuthorityChange, handle: &RuntimeHandle) {
        if matches!(change, AuthorityChange::RuntimeMissing) {
            self.backend.teardown(handle).await.unwrap();
            return;
        }
        if matches!(change, AuthorityChange::WorkspaceLease) {
            let workspace = self
                .store
                .list_workspaces(&self.sandbox_id, &Default::default())
                .await
                .unwrap()
                .items
                .pop()
                .unwrap();
            let expiry = workspace.work.lease.unwrap().expires_at;
            self.store
                .claim_workspace_work(
                    &workspace.id,
                    "successor",
                    expiry.clone(),
                    rfc3339_at(stamp_time(&expiry) + Duration::from_secs(60)),
                )
                .await
                .unwrap()
                .unwrap();
            return;
        }
        let store = &self.store;
        let mut parent = store.get_sandbox(&self.sandbox_id).await.unwrap().unwrap();
        let revision = parent.revision;
        match change {
            AuthorityChange::Credential => parent.credential.delivered = false,
            AuthorityChange::Status => parent.status = SandboxStatus::Retiring,
            AuthorityChange::Generation => {
                let binding = parent.runtime.as_mut().unwrap();
                let generation = binding.provision_generation.unwrap() + 1;
                binding.provision_generation = Some(generation);
                binding.runtime_id = format!("replacement-{}", binding.runtime_id);
                parent.lifecycle.runtime_generation_high_water = generation;
            }
            _ => unreachable!(),
        }
        parent.revision += 1;
        self.store.save_sandbox(revision, parent).await.unwrap();
    }
}

#[async_trait::async_trait]
impl HostedBackend for AdoptionProbe {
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
        self.events.push("adopt");
        if let Some(error) = self.rejection.lock().unwrap().clone() {
            return Err(error);
        }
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
        let HostedMutation::InitializeWorkspace(_) = request else {
            return self.backend.exchange_mutation(handle, request).await;
        };
        self.events.push("initialize");
        let change = self.after_initialize.lock().unwrap().take();
        if matches!(change, Some(AuthorityChange::RuntimeMissing)) {
            self.change_authority(AuthorityChange::RuntimeMissing, handle)
                .await;
            return self.backend.exchange_mutation(handle, request).await;
        }
        let result = self.backend.exchange_mutation(handle, request).await;
        if let (Ok(_), Some(change)) = (&result, change) {
            self.change_authority(change, handle).await;
        }
        result
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

struct Fixture {
    harness: Harness,
    parent: Sandbox,
    now: SystemTime,
    probe: Arc<AdoptionProbe>,
    worker: Arc<SandboxWorker>,
    homes: Arc<home_tests::Homes>,
    provisioner: Arc<DurableProfileWorkspaceProvisioner>,
    reference: WorkspaceProfileRef,
}

impl Fixture {
    async fn new() -> Self {
        let harness = Harness::new(Vec::new(), 1, Duration::from_secs(60)).await;
        let homes = home_tests::Homes::new(&harness);
        let parent = provision_profile_parent(&harness, &homes).await;
        harness.backend.record_workspace_recovery_requests();
        let now = SystemTime::now();
        let probe = Arc::new(AdoptionProbe {
            backend: harness.backend.clone(),
            store: harness.store.clone(),
            sandbox_id: parent.id.clone(),
            events: ActionLog::default(),
            rejection: Mutex::new(None),
            after_initialize: Mutex::new(None),
        });
        let adapter = Arc::new(
            CodexAdapter::new(probe.clone(), CodexSandboxSpec::default())
                .with_home_volumes(homes.clone()),
        );
        let profiles = Arc::new(InMemoryProfileStore::default());
        let reference = seed_workspace_profile(&profiles, 0).await;
        let provisioner = Arc::new(DurableProfileWorkspaceProvisioner::new(
            WorkspaceService::new(harness.store.clone(), profiles),
            WorkspaceWorker::new(
                WorkspaceWorkerDependencies {
                    store: harness.store.clone(),
                    adapter: adapter.clone(),
                },
                WorkspaceWorkerConfig::new("workspace", "test"),
            ),
        ));
        let mut dependencies = harness.worker_dependencies(
            harness.store.clone(),
            adapter,
            harness.credentials.clone(),
        );
        dependencies.workspaces = provisioner.clone();
        let mut config =
            SandboxWorkerConfig::new("parent", "test", runtime_image(), harness.policy.clone());
        config.lease_duration = Duration::from_secs(60);
        config.retry_delay = Duration::from_secs(5);
        Self {
            harness,
            parent,
            now,
            probe,
            worker: SandboxWorker::new(dependencies, config),
            homes,
            provisioner,
            reference,
        }
    }

    async fn complete_profile_workspace(
        &self,
        worker: &SandboxWorker,
        holder: &str,
    ) -> Result<(), SandboxStoreError> {
        let claimed = self
            .harness
            .store
            .claim_sandbox_work(
                &self.parent.id,
                holder,
                rfc3339_at(self.now),
                rfc3339_at(self.now + Duration::from_secs(60)),
            )
            .await?
            .expect("profile Workspace claim");
        worker
            .create_fixture_profile_workspace(claimed, 0, self.now)
            .await
    }

    fn alternate_worker(&self) -> Arc<SandboxWorker> {
        let adapter = CodexAdapter::new(self.probe.clone(), CodexSandboxSpec::default())
            .with_home_volumes(self.homes.clone());
        self.harness
            .worker_with_adapter("alternate", Arc::new(adapter))
    }

    fn handle(&self) -> RuntimeHandle {
        RuntimeHandle::new(&self.parent.runtime.as_ref().unwrap().runtime_id)
    }

    async fn replay(&self) -> Result<(), SandboxDependencyError> {
        self.provisioner
            .create_profile_workspace(
                &self.parent,
                &self.handle(),
                &self.reference,
                0,
                "parent-replay",
            )
            .await
    }

    async fn child(&self) -> layer2_core::sandbox::Workspace {
        let (store, id) = (&self.harness.store, &self.parent.id);
        let page = store
            .list_workspaces(id, &Default::default())
            .await
            .unwrap();
        let [child] = page.items.try_into().expect("exactly one child Workspace");
        child
    }
}

async fn provision_profile_parent(harness: &Harness, homes: &Arc<home_tests::Homes>) -> Sandbox {
    let mut parent = harness.create().await;
    let store = &harness.store;
    let adapter = CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
        .with_home_volumes(homes.clone());
    let mut home = SandboxHome::reserve(&parent.id, home_tests::home_policy()).unwrap();
    home.request.scope = homes.allocation_scope();
    parent.lifecycle.home = Some(Box::new(home.clone()));
    let revision = parent.revision;
    parent.revision += 1;
    store.save_sandbox(revision, parent.clone()).await.unwrap();

    home.bind(homes.prepare(&home.request).await.unwrap())
        .unwrap();
    let revision = parent.revision;
    parent.lifecycle.home = Some(Box::new(home));
    parent.revision += 1;
    store.save_sandbox(revision, parent.clone()).await.unwrap();

    let now = SystemTime::now();
    let material = harness.credentials.issue(&parent, 1, now).await.unwrap();
    let execution = layer2_core::sandbox::ProvisioningExecution::default();
    let revision = parent.revision;
    parent.credential.current = Some(material.authority.clone());
    parent.runtime = Some(
        SandboxWorker::bootstrap_fixture_runtime(
            &adapter,
            &parent,
            material,
            execution,
            rfc3339_at(now),
        )
        .await,
    );
    let at = rfc3339_at(now);
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.credential.key_generation = 1;
    parent.credential.delivered = true;
    parent.work.execution = Some(execution);
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    parent
        .work
        .schedule(SandboxWorkStep::CreateProfileWorkspace(0), at.clone());
    parent.updated_at = at;
    parent.revision += 1;
    store.save_sandbox(revision, parent.clone()).await.unwrap();
    parent
}

#[tokio::test]
async fn durable_provisioner_keeps_each_effect_proof_and_removes_only_outer_adoption() {
    let fixture = Fixture::new().await;
    fixture
        .complete_profile_workspace(&fixture.worker, "parent")
        .await
        .unwrap();
    assert_eq!(fixture.probe.events.snapshot(), ["adopt", "initialize"]);
    let parent = fixture.harness.stored(&fixture.parent.id).await;
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    assert_eq!(parent.operation_lease(), fixture.parent.operation_lease());
    let child = fixture.child().await;
    assert_eq!(child.status, WorkspaceStatus::Ready);
    assert!(child.work.is_settled());
    let events = fixture
        .harness
        .store
        .sandbox_events(&parent.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(events.iter().filter(|event| matches!(
        &event.kind,
        SandboxEventKind::WorkspaceReady { workspace_id, resolved_commit }
            if workspace_id == &child.id && Some(resolved_commit) == child.resolved_commit.as_ref()
    )).count(), 1);
    let requests = fixture.harness.backend.workspace_recovery_requests();
    let [(_, HostedMutation::InitializeWorkspace(initialize))] = requests.as_slice() else {
        panic!("expected exactly one Workspace initialization");
    };
    assert_eq!(initialize.request.workspace.workspace_id, child.id.as_str());
    assert_eq!(initialize.request.workspace.name, child.name);
    assert_eq!(
        initialize.request.setup.commands,
        child.profile.content.preparation_commands()
    );
    let provenance = initialize.provenance.as_ref().unwrap();
    assert_eq!(provenance.runtime.sandbox_id, parent.id.to_string());
    let boot = parent.runtime.unwrap().boot_id.unwrap();
    assert_eq!(provenance.runtime.boot_id, boot);
    assert!(provenance.originating_fence > 0);
}

#[tokio::test]
async fn already_ready_replay_still_requires_current_runtime_authority() {
    let fixture = Fixture::new().await;
    fixture.replay().await.unwrap();
    fixture.replay().await.unwrap();
    assert_eq!(
        fixture.probe.events.snapshot(),
        ["adopt", "initialize", "adopt"]
    );
    let handle = fixture.handle();
    fixture.probe.backend.teardown(&handle).await.unwrap();
    assert!(matches!(
        fixture.replay().await,
        Err(SandboxDependencyError::Transient(_))
    ));
    assert_eq!(
        fixture.probe.events.snapshot(),
        ["adopt", "initialize", "adopt", "adopt"]
    );
}

#[tokio::test]
async fn alternate_provisioner_retains_outer_adoption_before_invocation() {
    for refuse in [false, true] {
        let fixture = Fixture::new().await;
        if refuse {
            *fixture.probe.rejection.lock().unwrap() =
                Some(AdapterError::Rejected("refused".into()));
        }
        let worker = fixture.alternate_worker();
        fixture
            .complete_profile_workspace(&worker, "alternate")
            .await
            .unwrap();
        assert_eq!(fixture.probe.events.snapshot(), ["adopt"]);
        let actions = fixture.harness.actions.snapshot();
        assert_eq!(
            actions
                .iter()
                .any(|action| action.starts_with("workspace:")),
            !refuse
        );
    }
}

#[tokio::test]
async fn invalid_current_parent_refuses_effects_even_with_a_valid_caller_snapshot() {
    for change in [
        AuthorityChange::Credential,
        AuthorityChange::Status,
        AuthorityChange::RuntimeMissing,
        AuthorityChange::Generation,
    ] {
        let fixture = Fixture::new().await;
        let handle = fixture.handle();
        fixture.probe.change_authority(change, &handle).await;
        assert!(fixture.replay().await.is_err(), "{change:?}");
        let events = fixture.probe.events.snapshot();
        assert!(
            events.iter().all(|event| event == "adopt"),
            "{change:?}: {events:?}"
        );
    }
}

#[tokio::test]
async fn already_ready_replay_checks_fresh_parent_credential_before_adoption() {
    let fixture = Fixture::new().await;
    fixture.replay().await.unwrap();
    let before = fixture.probe.events.snapshot();
    let handle = fixture.handle();
    fixture
        .probe
        .change_authority(AuthorityChange::Credential, &handle)
        .await;
    assert!(matches!(
        fixture.replay().await,
        Err(SandboxDependencyError::Transient(_))
    ));
    assert_eq!(fixture.probe.events.snapshot(), before);
}

#[tokio::test]
async fn adoption_failures_keep_parent_categories_and_prevent_workspace_effects() {
    for (error, class) in [
        (AdapterError::Unavailable("unavailable".into()), None),
        (
            AdapterError::AtCapacity("capacity".into()),
            Some("resource_quota"),
        ),
        (
            AdapterError::Rejected("refused".into()),
            Some("terminal_validation"),
        ),
        (
            AdapterError::RuntimeContractMismatch(RuntimeContractMismatch {
                image: runtime_image(),
                expected: "4".into(),
                found: Some("2".into()),
            }),
            Some("terminal_security"),
        ),
    ] {
        let fixture = Fixture::new().await;
        *fixture.probe.rejection.lock().unwrap() = Some(error);
        let alternate = fixture.alternate_worker();
        fixture
            .complete_profile_workspace(&alternate, "alternate")
            .await
            .unwrap();
        assert_eq!(fixture.probe.events.snapshot(), ["adopt"]);
        let parent = fixture.harness.stored(&fixture.parent.id).await;
        match class {
            Some(class) => {
                assert_eq!(parent.status, SandboxStatus::Failed);
                assert_eq!(parent.failure.unwrap().class, class);
            }
            None => {
                assert_eq!(parent.status, SandboxStatus::Provisioning);
                assert_eq!(parent.operation_lease(), fixture.parent.operation_lease());
                assert!(fixture
                    .harness
                    .store
                    .list_workspaces(&parent.id, &Default::default())
                    .await
                    .unwrap()
                    .items
                    .is_empty());
                assert_eq!(parent.work.attempts, 1);
            }
        }
    }
}

#[tokio::test]
async fn authority_changes_after_initialize_refuse_child_and_parent_publication() {
    for change in [
        AuthorityChange::Credential,
        AuthorityChange::Status,
        AuthorityChange::RuntimeMissing,
        AuthorityChange::Generation,
        AuthorityChange::WorkspaceLease,
    ] {
        let fixture = Fixture::new().await;
        *fixture.probe.after_initialize.lock().unwrap() = Some(change);
        let result = fixture
            .complete_profile_workspace(&fixture.worker, "parent")
            .await;
        assert!(
            matches!(result, Ok(()) | Err(SandboxStoreError::Conflict)),
            "{change:?}: {result:?}"
        );
        let events = fixture.probe.events.snapshot();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.as_str() == "initialize")
                .count(),
            1,
            "{change:?}"
        );
        let parent = fixture.harness.stored(&fixture.parent.id).await;
        assert_ne!(parent.status, SandboxStatus::Active, "{change:?}");
        let child = fixture.child().await;
        assert_ne!(child.status, WorkspaceStatus::Ready, "{change:?}");
        if matches!(change, AuthorityChange::WorkspaceLease) {
            assert_eq!(child.work.lease.as_ref().unwrap().holder, "successor");
            assert_eq!(child.status, WorkspaceStatus::Preparing);
            assert!(child.resolved_commit.is_none());
            assert!(!child.work.is_settled());
        }
    }
}
