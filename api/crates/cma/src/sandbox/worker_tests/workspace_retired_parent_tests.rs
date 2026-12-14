use super::*;
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::retirement_archive::RetirementArchiveRequirement;
use layer2_core::sandbox::store::{
    SandboxStore, SandboxStoreError, WorkAuthorityProtocol, WorkspaceAdmissionStore as _,
    WorkspaceStore, WorkspaceWorkerStore,
};
use layer2_core::sandbox::{
    CreateInlineWorkspace, InlineWorkspaceSource, ProvisioningExecution, RuntimeBinding,
    TypedFailure, Workspace, WorkspaceService, WorkspaceStatus,
};
use layer2_core::{SandboxId, WorkspaceId};
use layer3_adapter::hosted::HostedBackend as _;
use layer3_adapter::RuntimeProvisionRequest;
use mongodb::bson::{doc, Document};

mod retire_after_pin_store;
use retire_after_pin_store::RetireAfterPinStore;

struct RetiredParentHomeStore(layer3_adapter::HomeVolumeAttachment);

#[async_trait::async_trait]
impl layer3_adapter::HomeVolumeStore for RetiredParentHomeStore {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        self.0.request.scope.clone()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }

    async fn prepare(
        &self,
        request: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeReceipt> {
        assert_eq!(*request, self.0.request);
        Ok(self.0.receipt.clone())
    }

    async fn verify(
        &self,
        attachment: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(attachment, &self.0);
        Ok(())
    }

    async fn remove(
        &self,
        _: &layer3_adapter::HomeVolumeRequest,
        _: Option<&layer3_adapter::HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        Ok(())
    }
}

struct Fixture {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    harness: Harness,
    service: Arc<WorkspaceService>,
    parent_id: SandboxId,
    now: SystemTime,
}

impl Fixture {
    async fn new() -> Self {
        use layer2_core::sandbox::SandboxHome;
        use layer3_adapter::{HomeVolumeReceipt, HomeVolumeScope, SandboxAdapter};

        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = Arc::new(store.with_workspace_authority_retry(true));
        let mut harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let mut parent = harness.create().await;
        let mut home = SandboxHome::reserve(&parent.id, home_tests::home_policy()).unwrap();
        home.request.scope = Some(
            HomeVolumeScope::from_authority("kubernetes-pvc-v1", &["local", "runtime", "test"])
                .unwrap(),
        );
        home.bind(HomeVolumeReceipt {
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "original-disk".into(),
            native_authority: None,
        })
        .unwrap();
        let homes = Arc::new(RetiredParentHomeStore(home.attachment().unwrap()));
        parent.lifecycle.home = Some(Box::new(home));
        parent.credential = MongoSandboxStore::retained_pause_fixture_sandbox().credential;
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = runtime_image();
        let adapter: Arc<dyn SandboxAdapter> = Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), config).with_home_volumes(homes),
        );
        harness.adapter = adapter;
        let handle = harness
            .adapter
            .provision_runtime(&RuntimeProvisionRequest::new(
                1,
                sandbox_spec(&parent, "test").unwrap(),
            ))
            .await
            .unwrap();
        let status = harness.adapter.runtime_status(&handle).await.unwrap();
        let runtime_id = layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation: 1,
            home_identity: status.home_identity,
            boot_id: status.boot_id.clone(),
        };
        harness
            .adapter
            .bootstrap_runtime(
                &handle,
                &layer3_adapter::wire::FencedRequest::new_v4(
                    1,
                    layer3_adapter::wire::v4::BootstrapRuntimePayload {
                        rt_op_id: layer2_core::DeterministicKeyTree::new(
                            parent.id.as_str(),
                            "fixture-bootstrap",
                            1,
                        )
                        .supervisor_operation_key("bootstrap")
                        .to_string(),
                        credential: layer3_adapter::wire::v4::CredentialPlan {
                            github_public_only: false,
                            value: layer3_adapter::RuntimeCredential::new("fixture-secret"),
                            custody_generation: Some(1),
                            github_route: None,
                        },
                        install: layer3_adapter::wire::v4::CommandPlan {
                            commands: vec![],
                            timeout_seconds: 10,
                            total_timeout_seconds: 10,
                            output_limit_bytes: 1024,
                        },
                        default_workspace: layer3_adapter::wire::v4::WorkspacePlan {
                            workspace_id: "wks_default_fixture".into(),
                            name: "workspace".into(),
                            source: layer3_adapter::WorkspaceSource::Init,
                            clone_depth: 1,
                            repository_connection_id: None,
                        },
                    },
                    layer3_adapter::wire::v4::MutationProvenance {
                        originating_fence: 1,
                        runtime: runtime_id,
                        workspace_id: None,
                    },
                ),
            )
            .await
            .unwrap();
        let now = SystemTime::now();
        let at = rfc3339_at(now);
        parent.runtime = Some(RuntimeBinding {
            runtime_id: handle.0.clone(),
            runtime_version: runtime_image(),
            boot_id: Some(status.boot_id),
            provision_generation: Some(1),
            bound_at: at.clone(),
        });
        parent.lifecycle.runtime_generation_high_water = 1;
        parent.status = SandboxStatus::Active;
        parent.work.settle(at.clone());
        parent.updated_at = at;
        parent.validate().unwrap();
        let parent_id = parent.id.clone();
        store.create_sandbox(parent).await.unwrap();
        let shard = layer2_core::sandbox_shard_id(parent_id.as_str());
        database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! { "_id": parent_id.as_str() },
                doc! { "$set": { "shard_id": i32::from(shard) } },
            )
            .await
            .unwrap();
        let service =
            WorkspaceService::new(store.clone(), Arc::new(InMemoryProfileStore::default()));
        Self {
            database,
            store,
            harness,
            service,
            parent_id,
            now,
        }
    }

    async fn stored_parent(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.parent_id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn create_preparing(&self, name: &str, pinned: bool) -> Workspace {
        let mut workspace = self
            .service
            .create_inline(
                &caller("owner", [Capability::UseOwnSandboxes]),
                &self.parent_id,
                CreateInlineWorkspace {
                    source: InlineWorkspaceSource::Empty,
                    name: Some(name.into()),
                },
            )
            .await
            .unwrap();
        let revision = workspace.revision;
        workspace.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
        workspace.work.ready_at = rfc3339_at(self.now);
        if pinned {
            workspace.work.execution = Some(ProvisioningExecution::default());
        }
        workspace.revision += 1;
        self.store
            .save_workspace(revision, workspace.clone())
            .await
            .unwrap();
        self.stored_workspace(&workspace.id).await
    }

    async fn save_parent(&self, mutate: impl FnOnce(&mut Sandbox)) -> Sandbox {
        let mut parent = self.stored_parent().await;
        let revision = parent.revision;
        mutate(&mut parent);
        parent.revision += 1;
        self.store
            .save_sandbox(revision, parent.clone())
            .await
            .unwrap();
        parent
    }

    async fn retire_parent(&self) -> Sandbox {
        let current = self.stored_parent().await;
        if let Some(binding) = &current.runtime {
            self.harness
                .backend
                .teardown(&RuntimeHandle::new(&binding.runtime_id))
                .await
                .unwrap();
        }
        self.save_parent(|parent| {
            parent.status = SandboxStatus::Retired;
            parent.retired_at = Some(rfc3339_at(self.now));
            parent.runtime = None;
            if let Some(home) = parent.lifecycle.home.as_mut() {
                home.released = true;
            }
            parent.lifecycle.checkpoint_capture = None;
            parent.lifecycle.runtime_provision = None;
            parent.work.settle(rfc3339_at(self.now));
        })
        .await
    }

    async fn make_workspace_due(&self, id: &WorkspaceId) {
        let past = rfc3339_at(SystemTime::now() - Duration::from_secs(5));
        let past_ms = mongodb::bson::DateTime::now().timestamp_millis() - 5_000;
        let current = self.stored_workspace(id).await;
        let rows = self.database.collection::<Document>("workspaces");
        let raw = rows
            .find_one(doc! { "_id": id.as_str() })
            .await
            .unwrap()
            .unwrap();
        let mut set = doc! {
            "work_ready_at": &past,
            "record.work.ready_at": &past,
        };
        if raw.contains_key("workspace_operation_claim") {
            set.insert("op_lease.lease_until_ms", past_ms);
        }
        if current.work.lease.is_some() {
            set.insert("work_lease_expires_at", &past);
            set.insert("record.work.lease.expires_at", &past);
        }
        rows.update_one(doc! { "_id": id.as_str() }, doc! { "$set": set })
            .await
            .unwrap();
    }

    fn worker(&self, holder: &str) -> Arc<WorkspaceWorker> {
        WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: self.store.clone(),
                adapter: self.harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new(holder, "test")
                .with_execution(ProvisioningExecution::default())
                .with_replicas(true)
                .with_prepare_observations(true),
        )
    }

    async fn stored_workspace(&self, id: &WorkspaceId) -> Workspace {
        self.store.get_workspace(id).await.unwrap().unwrap()
    }

    async fn finish(self) {
        self.database.drop().await.unwrap();
    }
}

fn assert_parent_retired_failure(workspace: &Workspace) {
    assert_eq!(workspace.status, WorkspaceStatus::Failed);
    assert!(workspace.work_is_settled());
    assert!(workspace.work.lease.is_none());
    assert_eq!(
        workspace.failed,
        Some(TypedFailure {
            class: "workspace_parent_retired".into(),
            detail: "parent sandbox is retiring or retired".into(),
        })
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn preparing_workspace_on_retired_parent_fails_terminally_across_all_preparing_steps() {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Preparation {
        Initial,
        ResolvedCommit,
        Recovery,
    }

    for (preparation, pinned) in [
        (Preparation::Initial, false),
        (Preparation::Initial, true),
        (Preparation::ResolvedCommit, true),
        (Preparation::Recovery, true),
    ] {
        let f = Fixture::new().await;
        let mut workspace = f.create_preparing("retired-child", pinned).await;
        match preparation {
            Preparation::Initial => {}
            Preparation::ResolvedCommit => {
                let revision = workspace.revision;
                workspace.record_resolved_commit("a".repeat(40)).unwrap();
                workspace.revision += 1;
                f.store
                    .save_workspace(revision, workspace.clone())
                    .await
                    .unwrap();
            }
            Preparation::Recovery => {
                let revision = workspace.revision;
                workspace.work.reset_schedule(rfc3339_at(f.now));
                workspace
                    .transition(
                        WorkspaceStatus::Failed,
                        rfc3339_at(f.now),
                        Some(TypedFailure {
                            class: "prepare_failed".into(),
                            detail: "previous prepare failed".into(),
                        }),
                    )
                    .unwrap();
                f.store
                    .save_workspace(revision, workspace.clone())
                    .await
                    .unwrap();
                f.database
                    .collection::<Document>("workspaces")
                    .update_one(
                        doc! { "_id": workspace.id.as_str() },
                        doc! { "$unset": { "op_lease": "" } },
                    )
                    .await
                    .unwrap();
                f.service
                    .recover_prepare(
                        &caller("owner", [Capability::UseOwnSandboxes]),
                        &workspace.id,
                        "recover-on-retired",
                    )
                    .await
                    .unwrap();
            }
        }
        f.retire_parent().await;

        let worker = f.worker("retired-worker");
        let run_at = SystemTime::now().max(f.now);
        assert!(worker.run_one(&workspace.id, run_at).await.unwrap());

        let settled = f.stored_workspace(&workspace.id).await;
        assert_parent_retired_failure(&settled);
        if preparation == Preparation::Recovery {
            assert_eq!(
                settled
                    .work
                    .prepare_recovery
                    .as_ref()
                    .unwrap()
                    .attempts
                    .last()
                    .unwrap()
                    .failed,
                settled.failed
            );
        }
        let events = f.store.sandbox_events(&f.parent_id, 0, 50).await.unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.kind,
                SandboxEventKind::WorkspaceFailed {
                    workspace_id,
                    failure,
                } if workspace_id == &workspace.id
                    && failure.class == "workspace_parent_retired"
            )
        }));
        let later = run_at + Duration::from_secs(3600);
        assert!(f
            .store
            .due_workspace_work(&rfc3339_at(later), 50)
            .await
            .unwrap()
            .is_empty());
        assert!(!worker.run_one(&workspace.id, later).await.unwrap());
        f.finish().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn preparing_workspace_on_retiring_parent_fails_terminally_and_stops_polling() {
    let f = Fixture::new().await;
    let workspace = f.create_preparing("retiring-child", false).await;
    f.save_parent(|parent| {
        parent.status = SandboxStatus::Retiring;
        parent.lifecycle.checkpoint_capture = None;
    })
    .await;

    let worker = f.worker("retiring-worker");
    assert!(worker.run_one(&workspace.id, f.now).await.unwrap());

    let settled = f.stored_workspace(&workspace.id).await;
    assert_parent_retired_failure(&settled);
    let events = f.store.sandbox_events(&f.parent_id, 0, 50).await.unwrap();
    assert!(events.iter().any(|event| {
        matches!(
            &event.kind,
            SandboxEventKind::WorkspaceFailed { workspace_id, failure }
                if workspace_id == &workspace.id && failure.class == "workspace_parent_retired"
        )
    }));
    let later = f.now + Duration::from_secs(3600);
    assert!(f
        .store
        .due_workspace_work(&rfc3339_at(later), 50)
        .await
        .unwrap()
        .is_empty());
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn preparing_workspace_keeps_retrying_for_non_retiring_or_held_parents() {
    enum ParentState {
        Paused,
        Failed,
        Provisioning,
        ProvisioningWithoutCredential,
        RetiringArchivePending,
    }

    for state in [
        ParentState::Paused,
        ParentState::Failed,
        ParentState::Provisioning,
        ParentState::ProvisioningWithoutCredential,
        ParentState::RetiringArchivePending,
    ] {
        let f = Fixture::new().await;
        let expected_claim = !matches!(state, ParentState::RetiringArchivePending);
        let workspace = match state {
            ParentState::RetiringArchivePending => {
                let mut workspace = f.create_preparing("retry-child", true).await;
                let mut held_parent = f.stored_parent().await;
                held_parent.id = SandboxId("sbx_archive_held".into());
                held_parent.name = "archive-held".into();
                held_parent.status = SandboxStatus::Provisioning;
                held_parent.runtime = None;
                held_parent.lifecycle.home = None;
                held_parent.revision = 1;
                held_parent.validate().unwrap();
                f.store.create_sandbox(held_parent.clone()).await.unwrap();
                let held_shard = layer2_core::sandbox_shard_id(held_parent.id.as_str());
                f.database
                    .collection::<Document>("sandboxes")
                    .update_one(
                        doc! { "_id": held_parent.id.as_str() },
                        doc! { "$set": { "shard_id": i32::from(held_shard) } },
                    )
                    .await
                    .unwrap();
                workspace.id = WorkspaceId("wks_archive_held".into());
                workspace.sandbox_id = held_parent.id.clone();
                workspace.revision = 1;
                f.store.create_workspace(workspace.clone()).await.unwrap();
                let archive = RetirementArchiveRequirement {
                    format: 1,
                    operation_id: "11111111-1111-4111-8111-111111111111".into(),
                    plan_sha256: "a".repeat(64),
                    source_sha256: "b".repeat(64),
                    exclusion_sha256: "c".repeat(64),
                    verified: None,
                };
                held_parent.status = SandboxStatus::Retiring;
                held_parent.lifecycle.retirement_archive = Some(archive.clone());
                held_parent.revision = 2;
                held_parent.validate().unwrap();
                f.database
                    .collection::<Document>("sandboxes")
                    .update_one(
                        doc! { "_id": held_parent.id.as_str() },
                        doc! { "$set": {
                            "status": "retiring",
                            "record.status": "retiring",
                            "record.lifecycle.retirement_archive": mongodb::bson::serialize_to_bson(&archive).unwrap(),
                            "revision": 2_i64,
                            "record.revision": 2_i64,
                        } },
                    )
                    .await
                    .unwrap();
                assert!(f
                    .store
                    .get_sandbox(&held_parent.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .retirement_archive_pending());
                workspace
            }
            _ => {
                let workspace = f.create_preparing("retry-child", true).await;
                f.save_parent(|parent| match state {
                    ParentState::Paused => {
                        parent.status = SandboxStatus::Paused;
                        parent.runtime = None;
                        let attachment = parent
                            .lifecycle
                            .home
                            .as_ref()
                            .unwrap()
                            .attachment()
                            .unwrap();
                        parent.lifecycle.home_recovery =
                            Some(Box::new(layer2_core::sandbox::SandboxHomeRecovery {
                                home_identity: attachment.identity().unwrap(),
                                source_generation: parent.lifecycle.runtime_generation_high_water,
                                resume_pause: None,
                            }));
                    }
                    ParentState::Failed => {
                        parent.status = SandboxStatus::Failed;
                        parent.failure = Some(TypedFailure {
                            class: "fixture_failed".into(),
                            detail: "fixture failure".into(),
                        });
                    }
                    ParentState::Provisioning => parent.status = SandboxStatus::Provisioning,
                    ParentState::ProvisioningWithoutCredential => {
                        parent.status = SandboxStatus::Provisioning;
                        parent.credential.current = None;
                        parent.credential.delivered = false;
                    }
                    _ => unreachable!(),
                })
                .await;
                workspace
            }
        };

        let result = f.worker("retry-worker").run_one(&workspace.id, f.now).await;
        let stored = f.stored_workspace(&workspace.id).await;
        assert_eq!(stored.status, WorkspaceStatus::Preparing);
        assert!(stored.is_initial_preparation());
        assert!(stored.failed.is_none());
        if expected_claim {
            assert!(result.unwrap());
            assert_eq!(stored.work.attempts, 1);
        } else {
            assert!(matches!(
                result,
                Ok(false) | Err(SandboxStoreError::Conflict)
            ));
        }
        f.finish().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn removing_workspace_stays_retryable_while_parent_is_retiring_and_completes_when_retired() {
    let f = Fixture::new().await;
    let workspace = f.create_preparing("removing-child", true).await;
    let worker = f.worker("remove-worker");
    let drained = worker.run_until_ready(&workspace.id, f.now).await.unwrap();
    assert_eq!(drained.workspace.status, WorkspaceStatus::Ready);

    let removing = f
        .store
        .begin_workspace_removal(&workspace.id, &workspace.owner, rfc3339_at(f.now))
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);

    f.save_parent(|parent| {
        parent.status = SandboxStatus::Retiring;
    })
    .await;
    f.make_workspace_due(&workspace.id).await;
    let run_at = SystemTime::now().max(f.now);
    assert!(worker.run_one(&workspace.id, run_at).await.unwrap());
    let still_removing = f.stored_workspace(&workspace.id).await;
    assert_eq!(still_removing.status, WorkspaceStatus::Removing);
    assert_eq!(
        still_removing.operation_kind(),
        Some(layer2_core::sandbox::lifecycle::MajorOpKind::RemoveWorkspace)
    );
    assert_eq!(still_removing.work.attempts, 1);
    assert!(still_removing.failed.is_none());

    f.retire_parent().await;
    f.make_workspace_due(&workspace.id).await;
    assert!(worker
        .run_one(&workspace.id, SystemTime::now())
        .await
        .unwrap());
    let removed = f.stored_workspace(&workspace.id).await;
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert!(removed.work_is_settled());
    assert!(removed.failed.is_none());
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pre_retirement_claim_defers_and_fresh_post_retirement_claim_fails_terminally() {
    let f = Fixture::new().await;
    let workspace = f.create_preparing("raced-child", false).await;
    let store = Arc::new(RetireAfterPinStore {
        inner: f.store.clone(),
        parent_id: f.parent_id.clone(),
        retire_once: AtomicBool::new(true),
    });
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store,
            adapter: f.harness.adapter.clone(),
        },
        WorkspaceWorkerConfig::new("raced-worker", "test")
            .with_execution(ProvisioningExecution::default())
            .with_replicas(true),
    );

    // First claim captured Active parent; retirement landed before runtime() ran.
    // Under fenced Mongo parent authority, the stale pre-retirement claim is
    // refused with Conflict and must never settle terminally.
    let first = worker.run_one(&workspace.id, f.now).await;
    assert_eq!(first, Err(SandboxStoreError::Conflict));
    assert_eq!(f.stored_parent().await.status, SandboxStatus::Retiring);
    let deferred = f.stored_workspace(&workspace.id).await;
    assert_eq!(deferred.status, WorkspaceStatus::Preparing);
    assert!(deferred.work.execution.is_some());
    assert!(deferred.failed.is_none());
    let events = f.store.sandbox_events(&f.parent_id, 0, 50).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| matches!(event.kind, SandboxEventKind::WorkspaceFailed { .. })));

    // Next fresh claim captures Retiring parent and settles terminally once.
    f.make_workspace_due(&workspace.id).await;
    assert!(worker
        .run_one(&workspace.id, SystemTime::now())
        .await
        .unwrap());
    let settled = f.stored_workspace(&workspace.id).await;
    assert_parent_retired_failure(&settled);
    f.finish().await;
}
