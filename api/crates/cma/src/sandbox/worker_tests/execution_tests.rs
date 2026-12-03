use super::*;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::sandbox::store::{SandboxTransaction, SandboxTransactionStore, WorkspaceStore};
use layer2_core::sandbox::{CreateWorkspace, ProvisioningExecution, WorkspaceService};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::RuntimeObservation;

#[path = "execution_tests/b2_mongo_contracts.rs"]
mod b2_mongo_contracts;
pub(super) use b2_mongo_contracts::active_workspace_policy_fixture;
#[path = "execution_tests/create_receiver.rs"]
mod create_receiver;
#[path = "execution_tests/k1_cold.rs"]
pub(super) mod k1_cold;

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

fn lose_mutation_reply(harness: &mut Harness, parent: &Sandbox) -> Arc<AtomicBool> {
    let pending = Arc::new(AtomicBool::new(false));
    let backend = LoseMutationReply {
        inner: harness.backend.clone(),
        pending: pending.clone(),
    };
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    harness.adapter = Arc::new(
        CodexAdapter::with_backend(backend, CodexSandboxSpec::default())
            .with_home_volumes(Arc::new(b2_mongo_contracts::InstallationHome(home))),
    );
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pending_bootstrap_replays_the_persisted_policy_after_deployment_changes() {
    b2_mongo_contracts::exercise_bootstrap_policy_replay(b2_mongo_contracts::Source::Managed).await;
}

async fn assert_cold_policy_cannot_be_erased(
    store: &crate::store::MongoSandboxStore,
    id: &SandboxId,
    at: &str,
) {
    let current = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(current.status, SandboxStatus::Active);
    assert_eq!(current.work.execution, Some(custom_execution()));
    let mut changed = current.clone();
    changed.revision += 1;
    changed.work.execution = None;
    assert_eq!(
        store.save_sandbox(current.revision, changed.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: current.revision,
                sandbox: Box::new(changed),
                event_at: at.to_owned(),
                event: SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active,
                },
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_sandbox(id).await.unwrap(), Some(current));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_clone_and_setup_replay_the_first_persisted_policy() {
    let (store, database, mut harness, parent) =
        b2_mongo_contracts::active_workspace_policy_fixture().await;
    let lose_reply = lose_mutation_reply(&mut harness, &parent);
    harness.backend.record_workspace_recovery_requests();
    let profile_fixture = InMemoryProfileStore::default();
    let reference = seed_workspace_profile(&profile_fixture, 0).await;
    let profile = profile_fixture
        .workspace_profile(&reference.id)
        .await
        .unwrap()
        .unwrap();
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    profiles.create_workspace_profile(profile).await.unwrap();
    profiles
        .publish_workspace_profile(&reference.id, 1, layer2_core::now_rfc3339())
        .await
        .unwrap();
    let store = Arc::new(store);
    let service = WorkspaceService::new(store.clone(), profiles);
    let workspace = service
        .create(
            &caller("owner", [Capability::UseOwnSandboxes]),
            &parent.id,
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
                store: store.clone(),
                adapter: harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("workspace", "test").with_execution(execution),
        )
    };
    let now = SystemTime::now();
    let original = worker(custom_execution());
    lose_reply.store(true, Ordering::SeqCst);
    assert!(original.run_one(&workspace.id, now).await.unwrap());
    assert_eq!(harness.backend.workspace_recovery_requests().len(), 1);
    let runtime = RuntimeHandle::new(&parent.runtime.as_ref().unwrap().runtime_id);
    let snapshot = harness.backend.snapshot(&runtime).await.unwrap();
    let prepared = &snapshot.workspaces[&workspace.name];
    assert_eq!(prepared.workspace_id, workspace.id.as_str());
    let pending = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(
        pending.status,
        layer2_core::sandbox::WorkspaceStatus::Preparing
    );
    assert_eq!(pending.work.execution, Some(custom_execution()));
    let at = layer2_core::now_rfc3339();
    let mut changed = pending.clone();
    changed
        .record_resolved_commit(prepared.resolved_commit.clone())
        .unwrap();
    changed.work.reset_schedule(at.clone());
    changed.work.execution = Some(ProvisioningExecution::default());
    changed
        .transition(
            layer2_core::sandbox::WorkspaceStatus::Ready,
            at.clone(),
            None,
        )
        .unwrap();
    assert_eq!(
        store
            .commit(SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime: None,
                expected_revision: pending.revision,
                workspace: Box::new(changed),
                event_at: at,
                event: SandboxEventKind::WorkspaceReady {
                    workspace_id: workspace.id.clone(),
                    resolved_commit: prepared.resolved_commit.clone(),
                },
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap().as_ref(),
        Some(&pending)
    );
    let replacement = worker(ProvisioningExecution::default());
    let row = database
        .collection::<mongodb::bson::Document>("workspaces")
        .find_one(mongodb::bson::doc! {"_id": workspace.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let incumbent = mongodb::bson::deserialize_from_document::<
        layer2_core::sandbox::lifecycle::ActiveOpLease,
    >(row.get_document("op_lease").unwrap().clone())
    .unwrap();
    let lease_expires_at = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(incumbent.lease_until_ms).unwrap());
    let mut retry_at = stamp_time(&pending.work.ready_at).max(lease_expires_at);
    if let Some(lease) = &pending.work.lease {
        retry_at = retry_at.max(stamp_time(&lease.expires_at));
    }
    if let Ok(wait) = retry_at.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait).await;
    }
    let now = SystemTime::now();
    assert!(replacement.run_one(&workspace.id, now).await.unwrap());
    assert!(!replacement.run_one(&workspace.id, now).await.unwrap());
    let requests = harness.backend.workspace_recovery_requests();
    let [(first_handle, HostedMutation::InitializeWorkspace(first)), (retry_handle, HostedMutation::InitializeWorkspace(retry))] =
        requests.as_slice()
    else {
        panic!("expected a Workspace initialization and its replay");
    };
    assert_eq!(first_handle, retry_handle);
    assert_eq!(
        retry_handle.as_str(),
        parent.runtime.as_ref().unwrap().runtime_id
    );
    assert!(first.authority_fence > 0);
    assert_eq!(first.request, retry.request);
    assert_eq!(first.provenance, retry.provenance);
    assert!(retry.authority_fence >= first.authority_fence);
    assert_eq!(retry.request.workspace.clone_depth, 2);
    assert_eq!(retry.request.setup.timeout_seconds, 20);
    assert_eq!(retry.request.setup.total_timeout_seconds, 30);
    let current = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert!(current.work_is_settled());
    assert_eq!(current.status, layer2_core::sandbox::WorkspaceStatus::Ready);
    assert_eq!(current.work.execution, Some(custom_execution()));
    let mut changed = current.clone();
    changed.revision += 1;
    changed.work.execution = Some(ProvisioningExecution::default());
    assert_eq!(
        store.save_workspace(current.revision, changed).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(current)
    );
    database.drop().await.unwrap();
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

#[test]
fn cold_workspace_seed_uses_the_reserved_binding_workspace() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use crate::sandbox::worker::native_create::ColdWorkspaceSeed;
    use layer2_core::profiles::{
        content_digest, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use layer2_core::WorkspaceId;
    use layer3_adapter::WorkspaceSource;
    let workspace_id = WorkspaceId("wks_binding_reserved".into());
    let repository = "https://github.com/fixture-owner/fixture-repository";
    let reference = "a".repeat(40);
    let content = WorkspaceProfileContent {
        location: WorkspaceLocation::RepositorySnapshot {
            url: repository.into(),
            reference: Some(reference.clone()),
            connection_id: Some("fixture-connection".into()),
        },
        name: "bound-workspace".into(),
        setup_commands: vec![],
        agent_profiles: vec![],
    };
    let seed = ColdWorkspaceSeed {
        id: workspace_id.clone(),
        profile: WorkspaceProfileSnapshot {
            id: layer2_core::WorkspaceProfileId("wkp_fixture".into()),
            revision: 1,
            digest: content_digest(&content).unwrap(),
            content,
        },
    };
    let plan = seed.plan(12).unwrap();
    assert_eq!(plan.workspace_id, workspace_id.as_str());
    assert_eq!(plan.name, "bound-workspace");
    assert_eq!(plan.clone_depth, 12);
    assert_eq!(
        plan.repository_connection_id.as_deref(),
        Some("fixture-connection")
    );
    assert_eq!(
        plan.source,
        WorkspaceSource::RepositorySnapshot {
            url: repository.into(),
            reference: Some(reference),
        }
    );
    let mut invalid = seed;
    invalid.profile.content.name.clear();
    assert!(matches!(invalid.plan(12), Err(PhaseBError::Fatal)));
}

pub(super) async fn seed_cold_workspace_profiles(
    store: &crate::store::MongoProfileStore,
    sandbox: &mut Sandbox,
) {
    seed_agentless_workspace_profiles(store, sandbox, 2).await;
}

pub(super) async fn seed_agentless_workspace_profiles(
    store: &crate::store::MongoProfileStore,
    sandbox: &mut Sandbox,
    count: u16,
) {
    use layer2_core::profiles::store::WorkspaceProfileStore as _;
    let at = layer2_core::now_rfc3339();
    sandbox.profile.content.workspace_profiles.clear();
    for index in 0..count {
        let id = WorkspaceProfileId::generate();
        let name = format!("cold-profile-{index}");
        store
            .create_workspace_profile(WorkspaceProfile {
                internal: false,
                id: id.clone(),
                owner: sandbox.owner.clone(),
                name: name.clone(),
                description: "Cold publication fixture".into(),
                visibility: ProfileVisibility::Private,
                forked_from: None,
                uses_count: 0,
                draft: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory { name: name.clone() },
                    name,
                    setup_commands: Vec::new(),
                    agent_profiles: Vec::new(),
                },
                draft_version: 1,
                created_at: at.clone(),
                updated_at: at.clone(),
                retired_at: None,
            })
            .await
            .unwrap();
        let published = store
            .publish_workspace_profile(&id, 1, at.clone())
            .await
            .unwrap();
        sandbox
            .profile
            .content
            .workspace_profiles
            .push(WorkspaceProfileRef::new(id, published.revision));
    }
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
}

pub(super) async fn assert_cold_create_replay(
    client: &mongodb::Client,
    database: &str,
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    receipt: crate::sandbox::worker::native_create::ColdCreateReceipt,
    original_at: &str,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::MongoSandboxStore;
    use mongodb::bson::{doc, Document};
    let fresh = MongoSandboxStore::open(client, database).await.unwrap();
    let custody = fresh.create_credential_custody_fixture().await;
    let rows = client
        .database(database)
        .collection::<Document>("workspaces");
    let filter = doc! {"sandbox_id": ctx.sandbox_id.as_str()};
    let default_id = receipt
        .bootstrap
        .receipt
        .default_workspace
        .workspace_id
        .clone();
    let default = rows
        .find_one(doc! {"_id": &default_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(default.get_str("status").unwrap(), "ready");
    let next = rows
        .find_one(doc! {
            "sandbox_id": ctx.sandbox_id.as_str(), "origin_index": 1,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.get_str("status").unwrap(), "preparing");
    let lease = next.get_document("op_lease").unwrap();
    assert_eq!(lease.get_str("op_kind").unwrap(), "create_workspace");
    assert_eq!(rows.count_documents(filter.clone()).await.unwrap(), 2);
    let events = fresh.sandbox_events(&ctx.sandbox_id, 0, 100).await.unwrap();
    let debts = client
        .database(database)
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    let debt_count = debts.count_documents(filter.clone()).await.unwrap();
    let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(60));
    assert_ne!(later, original_at);
    assert_eq!(
        fresh
            .commit_cold_create(ctx, &custody, receipt, &later)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(rows.count_documents(filter.clone()).await.unwrap(), 2);
    assert_eq!(
        rows.find_one(doc! {"_id": default_id})
            .await
            .unwrap()
            .unwrap(),
        default
    );
    assert_eq!(
        rows.find_one(doc! {"_id": next.get_str("_id").unwrap()})
            .await
            .unwrap()
            .unwrap(),
        next
    );
    assert_eq!(
        fresh.sandbox_events(&ctx.sandbox_id, 0, 100).await.unwrap(),
        events
    );
    assert_eq!(debts.count_documents(filter).await.unwrap(), debt_count);
}
