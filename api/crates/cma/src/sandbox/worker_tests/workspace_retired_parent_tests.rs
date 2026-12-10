use super::*;
use crate::sandbox::checkpoint_maintenance::SandboxCheckpointMaintenance;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::sandbox::retirement_archive::RetirementArchiveRequirement;
use layer2_core::sandbox::store::{
    WorkAuthorityProtocol, WorkspaceAdmissionStore as _, WorkspaceStore as _,
    WorkspaceWorkerStore as _,
};
use layer2_core::sandbox::{
    CreateInlineWorkspace, InlineWorkspaceSource, ProvisioningExecution, TypedFailure, Workspace,
    WorkspaceService, WorkspaceStatus, WorkspaceWorkStep, SANDBOX_CHECKPOINT_INTERVAL_SECONDS,
};
use layer2_core::WorkspaceId;
use layer3_adapter::hosted::HostedBackend as _;

mod retire_after_pin_store;
use retire_after_pin_store::RetireAfterPinStore;

struct Fixture {
    harness: Harness,
    service: Arc<WorkspaceService>,
    parent_id: SandboxId,
    now: SystemTime,
}

impl Fixture {
    async fn new() -> Self {
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let created = harness.create().await;
        let now = start_time(&created) + Duration::from_secs(60);
        harness.drive_active(&created.id, now).await;
        let service = WorkspaceService::new(
            harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
        );
        Self {
            harness,
            service,
            parent_id: created.id,
            now,
        }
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
        self.harness
            .store
            .save_workspace(revision, workspace.clone())
            .await
            .unwrap();
        workspace
    }

    async fn save_parent(&self, mutate: impl FnOnce(&mut Sandbox)) -> Sandbox {
        let mut parent = self.harness.stored(&self.parent_id).await;
        let revision = parent.revision;
        mutate(&mut parent);
        parent.revision += 1;
        self.harness
            .store
            .save_sandbox(revision, parent.clone())
            .await
            .unwrap();
        parent
    }

    async fn retire_parent(&self) -> Sandbox {
        let current = self.harness.stored(&self.parent_id).await;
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
            parent.lifecycle.checkpoint_capture = None;
            parent.lifecycle.operation = None;
            parent.lifecycle.runtime_provision = None;
            parent.work.step = SandboxWorkStep::None;
            parent.work.lease = None;
        })
        .await
    }

    fn worker(&self, holder: &str) -> Arc<WorkspaceWorker> {
        WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: self.harness.store.clone(),
                adapter: self.harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new(holder, "test")
                .with_execution(ProvisioningExecution::default())
                .with_replicas(true)
                .with_prepare_observations(true),
        )
    }

    async fn stored_workspace(&self, id: &WorkspaceId) -> Workspace {
        self.harness.store.get_workspace(id).await.unwrap().unwrap()
    }
}

fn assert_parent_retired_failure(workspace: &Workspace) {
    assert_eq!(workspace.status, WorkspaceStatus::Failed);
    assert_eq!(workspace.work.step, WorkspaceWorkStep::None);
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
async fn preparing_workspace_on_retired_parent_fails_terminally_across_all_preparing_steps() {
    for (step, pinned) in [
        (WorkspaceWorkStep::Prepare, false),
        (WorkspaceWorkStep::Prepare, true),
        (WorkspaceWorkStep::Setup, true),
        (WorkspaceWorkStep::RecoverPrepare, true),
    ] {
        let f = Fixture::new().await;
        let mut workspace = f.create_preparing("retired-child", pinned).await;
        match step {
            WorkspaceWorkStep::Prepare => {}
            WorkspaceWorkStep::Setup => {
                let revision = workspace.revision;
                workspace.record_resolved_commit("a".repeat(40)).unwrap();
                workspace
                    .work
                    .schedule(WorkspaceWorkStep::Setup, rfc3339_at(f.now));
                workspace.revision += 1;
                f.harness
                    .store
                    .save_workspace(revision, workspace.clone())
                    .await
                    .unwrap();
            }
            WorkspaceWorkStep::RecoverPrepare => {
                let revision = workspace.revision;
                workspace
                    .work
                    .schedule(WorkspaceWorkStep::None, rfc3339_at(f.now));
                workspace
                    .transition(
                        WorkspaceStatus::Failed,
                        rfc3339_at(f.now),
                        Some(TypedFailure {
                            class: "workspace_prepare_outcome_unknown".into(),
                            detail: "previous prepare failed".into(),
                        }),
                    )
                    .unwrap();
                f.harness
                    .store
                    .save_workspace(revision, workspace.clone())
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
            _ => unreachable!(),
        }
        f.retire_parent().await;

        let worker = f.worker("retired-worker");
        assert!(worker.run_one(&workspace.id, f.now).await.unwrap());

        let settled = f.stored_workspace(&workspace.id).await;
        assert_parent_retired_failure(&settled);
        if step == WorkspaceWorkStep::RecoverPrepare {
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
        let events = f
            .harness
            .store
            .sandbox_events(&f.parent_id, 0, 50)
            .await
            .unwrap();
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
        let later = f.now + Duration::from_secs(3600);
        assert!(f
            .harness
            .store
            .due_workspace_work(&rfc3339_at(later), 50)
            .await
            .unwrap()
            .is_empty());
        assert!(!worker.run_one(&workspace.id, later).await.unwrap());
    }
}

#[tokio::test]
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
    let events = f
        .harness
        .store
        .sandbox_events(&f.parent_id, 0, 50)
        .await
        .unwrap();
    assert!(events.iter().any(|event| {
        matches!(
            &event.kind,
            SandboxEventKind::WorkspaceFailed { workspace_id, failure }
                if workspace_id == &workspace.id && failure.class == "workspace_parent_retired"
        )
    }));
    let later = f.now + Duration::from_secs(3600);
    assert!(f
        .harness
        .store
        .due_workspace_work(&rfc3339_at(later), 50)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn preparing_workspace_keeps_retrying_for_non_retiring_or_held_parents() {
    enum ParentState {
        Paused,
        Failed,
        Provisioning,
        InstallingWithoutCredential,
        ActiveCheckpointCapture,
        RetiringCheckpointCapture,
        RetiringArchivePending,
    }

    for state in [
        ParentState::Paused,
        ParentState::Failed,
        ParentState::Provisioning,
        ParentState::InstallingWithoutCredential,
        ParentState::ActiveCheckpointCapture,
        ParentState::RetiringCheckpointCapture,
        ParentState::RetiringArchivePending,
    ] {
        let f = Fixture::new().await;
        let expected_claim = !matches!(
            state,
            ParentState::ActiveCheckpointCapture
                | ParentState::RetiringCheckpointCapture
                | ParentState::RetiringArchivePending
        );
        let workspace = match state {
            ParentState::ActiveCheckpointCapture | ParentState::RetiringCheckpointCapture => {
                let capture_at =
                    f.now + Duration::from_secs(SANDBOX_CHECKPOINT_INTERVAL_SECONDS + 1);
                let maintenance = SandboxCheckpointMaintenance::new(
                    f.harness.store.clone(),
                    f.harness.adapter.clone(),
                    "test".into(),
                    "capture".into(),
                );
                maintenance.run_once(capture_at).await.unwrap();
                let mut parent = f.harness.stored(&f.parent_id).await;
                assert!(parent.lifecycle.checkpoint_capture.is_some());
                if matches!(state, ParentState::RetiringCheckpointCapture) {
                    let rev = parent.revision;
                    parent.begin_retirement(rfc3339_at(capture_at)).unwrap();
                    f.harness
                        .store
                        .save_sandbox(rev, parent.clone())
                        .await
                        .unwrap();
                }
                let mut ws = crate::store::agent_access_fixtures::workspace(&parent, "held");
                ws.status = WorkspaceStatus::Preparing;
                ws.resolved_commit = None;
                ws.ready_at = None;
                ws.work = layer2_core::sandbox::WorkspaceWorkState::new(
                    WorkspaceWorkStep::Prepare,
                    rfc3339_at(f.now),
                );
                ws.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
                ws.work.execution = Some(ProvisioningExecution::default());
                ws.revision = 1;
                f.harness.store.create_workspace(ws.clone()).await.unwrap();
                ws
            }
            ParentState::RetiringArchivePending => {
                let mut workspace = f.create_preparing("retry-child", true).await;
                let mut held_parent = f.harness.stored(&f.parent_id).await;
                held_parent.id = SandboxId("sbx_archive_held".into());
                held_parent.name = "archive-held".into();
                held_parent.status = SandboxStatus::Retiring;
                held_parent.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
                    format: 1,
                    operation_id: "11111111-1111-4111-8111-111111111111".into(),
                    plan_sha256: "a".repeat(64),
                    source_sha256: "b".repeat(64),
                    exclusion_sha256: "c".repeat(64),
                    verified: None,
                });
                held_parent.revision = 1;
                f.harness
                    .store
                    .create_sandbox(held_parent.clone())
                    .await
                    .unwrap();
                workspace.id = WorkspaceId("wks_archive_held".into());
                workspace.sandbox_id = held_parent.id;
                workspace.revision = 1;
                f.harness
                    .store
                    .create_workspace(workspace.clone())
                    .await
                    .unwrap();
                workspace
            }
            _ => {
                let workspace = f.create_preparing("retry-child", true).await;
                f.save_parent(|parent| match state {
                    ParentState::Paused => parent.status = SandboxStatus::Paused,
                    ParentState::Failed => parent.status = SandboxStatus::Failed,
                    ParentState::Provisioning => parent.status = SandboxStatus::Provisioning,
                    ParentState::InstallingWithoutCredential => {
                        parent.status = SandboxStatus::Installing;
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
        assert_eq!(stored.work.step, WorkspaceWorkStep::Prepare);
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
    }
}

#[tokio::test]
async fn removing_workspace_stays_retryable_while_parent_is_retiring_and_completes_when_retired() {
    let f = Fixture::new().await;
    let workspace = f.create_preparing("removing-child", true).await;
    let worker = f.worker("remove-worker");
    let drained = worker.run_until_ready(&workspace.id, f.now).await.unwrap();
    assert_eq!(drained.workspace.status, WorkspaceStatus::Ready);

    let removing = f
        .harness
        .store
        .begin_workspace_removal(&workspace.id, &workspace.owner, rfc3339_at(f.now))
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);

    f.save_parent(|parent| {
        parent.status = SandboxStatus::Retiring;
    })
    .await;
    assert!(worker.run_one(&workspace.id, f.now).await.unwrap());
    let still_removing = f.stored_workspace(&workspace.id).await;
    assert_eq!(still_removing.status, WorkspaceStatus::Removing);
    assert_eq!(still_removing.work.step, WorkspaceWorkStep::Remove);
    assert_eq!(still_removing.work.attempts, 1);
    assert!(still_removing.failed.is_none());

    f.retire_parent().await;
    let retry_at = f.now + Duration::from_secs(31);
    assert!(worker.run_one(&workspace.id, retry_at).await.unwrap());
    let removed = f.stored_workspace(&workspace.id).await;
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(removed.work.step, WorkspaceWorkStep::None);
    assert!(removed.failed.is_none());
}

#[tokio::test]
async fn pre_retirement_claim_defers_and_fresh_post_retirement_claim_fails_terminally() {
    let f = Fixture::new().await;
    let workspace = f.create_preparing("raced-child", false).await;
    let store = Arc::new(RetireAfterPinStore {
        inner: f.harness.store.clone(),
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
    assert!(worker.run_one(&workspace.id, f.now).await.unwrap());
    let deferred = f.stored_workspace(&workspace.id).await;
    assert_eq!(deferred.status, WorkspaceStatus::Preparing);
    assert_eq!(deferred.work.attempts, 1);
    assert!(deferred.failed.is_none());

    // Next fresh claim captures Retiring parent and settles terminally once.
    let retry_at = f.now + Duration::from_secs(31);
    assert!(worker.run_one(&workspace.id, retry_at).await.unwrap());
    let settled = f.stored_workspace(&workspace.id).await;
    assert_parent_retired_failure(&settled);
}
