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
    assert_eq!(retry.request.install.timeout_seconds, 20);
    assert_eq!(retry.request.install.total_timeout_seconds, 30);
    let current = harness.stored(&created.id).await;
    assert_eq!(current.status, SandboxStatus::Active);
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
    assert!(current.work_is_settled());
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
    use layer2_core::profiles::store::WorkspaceProfileStore as _;
    let at = layer2_core::now_rfc3339();
    sandbox.profile.content.workspace_profiles.clear();
    for index in 0..2 {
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
