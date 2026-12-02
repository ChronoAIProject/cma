use super::*;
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
    WorkspaceService, WorkspaceStatus,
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
        parent.revision = revision + 1;
        self.harness
            .store
            .save_sandbox(revision, parent.clone())
            .await
            .unwrap();
        parent
    }

    async fn mark_parent_retiring(&self) -> Sandbox {
        self.save_parent(|parent| stage_retirement(parent, self.now))
            .await
    }

    async fn retire_parent(&self) -> Sandbox {
        let mut current = self.harness.stored(&self.parent_id).await;
        if current.status != SandboxStatus::Retiring {
            current = self.mark_parent_retiring().await;
        }
        if let Some(binding) = &current.runtime {
            self.harness
                .backend
                .teardown(&RuntimeHandle::new(&binding.runtime_id))
                .await
                .unwrap();
        }
        self.save_parent(|parent| {
            let at = rfc3339_at(self.now);
            parent.runtime = None;
            parent.lifecycle.checkpoint_capture = None;
            parent.lifecycle.runtime_provision = None;
            parent.work.settle(at.clone());
            parent.transition(SandboxStatus::Retired, at, None).unwrap();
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

fn stage_retirement(parent: &mut Sandbox, now: SystemTime) {
    let now_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        parent.operation_lease(),
        layer2_core::DeterministicKeyTree::ingress_scope_key(
            parent.owner.as_str(),
            "retire_sandbox",
            parent.id.as_str(),
        ),
        MajorOpKind::RetireSandbox,
        "fixture-workspace-retirement".into(),
        now_ms,
    )
    .unwrap();
    parent.begin_retirement(rfc3339_at(now), lease).unwrap();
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
                f.harness
                    .store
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
        }
        f.retire_parent().await;

        let worker = f.worker("retired-worker");
        assert!(worker.run_one(&workspace.id, f.now).await.unwrap());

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
    f.mark_parent_retiring().await;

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
                let mut held_parent = f.harness.stored(&f.parent_id).await;
                held_parent.id = SandboxId("sbx_archive_held".into());
                held_parent.name = "archive-held".into();
                held_parent.hydrate_operation_lease(None);
                stage_retirement(&mut held_parent, f.now);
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
                    ParentState::Paused => {
                        parent.status = SandboxStatus::Paused;
                        parent.runtime = None;
                    }
                    ParentState::Failed => {
                        parent.status = SandboxStatus::Failed;
                        parent.failure = Some(TypedFailure {
                            class: "fixture_parent_failure".into(),
                            detail: "parent failed before Workspace preparation".into(),
                        });
                    }
                    ParentState::Provisioning => parent.status = SandboxStatus::Provisioning,
                    ParentState::ProvisioningWithoutCredential => {
                        parent.status = SandboxStatus::Provisioning;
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

    f.mark_parent_retiring().await;
    assert!(worker.run_one(&workspace.id, f.now).await.unwrap());
    let still_removing = f.stored_workspace(&workspace.id).await;
    assert_eq!(still_removing.status, WorkspaceStatus::Removing);
    assert_eq!(
        still_removing.operation_kind(),
        Some(layer2_core::sandbox::lifecycle::MajorOpKind::RemoveWorkspace)
    );
    assert_eq!(still_removing.work.attempts, 1);
    assert!(still_removing.failed.is_none());

    f.retire_parent().await;
    let retry_at = f.now + Duration::from_secs(31);
    assert!(worker.run_one(&workspace.id, retry_at).await.unwrap());
    let removed = f.stored_workspace(&workspace.id).await;
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert!(removed.work_is_settled());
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
