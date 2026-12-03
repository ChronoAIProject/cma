use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer3_adapter::RuntimeProvisionRequest;
use std::future::Future;
use std::sync::Mutex;

mod phase_c_log;
mod phase_c_probe;
mod profile_roster;
mod public_pause;
pub(in crate::sandbox::worker_tests) mod ready_slot;
mod retained;
mod roster_entry_points;
mod roster_fixtures;
mod settled_lease;

pub(super) enum ColdAllocationInterruption {
    BeforeProviderCall,
    AfterProviderApply,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ColdAllocationAttempt {
    pub(super) sandbox_id: String,
    pub(super) allocation_key: String,
    pub(super) generation: u64,
    pub(super) applied: Option<RuntimeHandle>,
}

pub(super) struct ColdAllocationFault {
    next: Mutex<Option<ColdAllocationInterruption>>,
    attempts: Mutex<Vec<ColdAllocationAttempt>>,
}

impl ColdAllocationFault {
    pub(super) fn new(interruption: ColdAllocationInterruption) -> Self {
        Self {
            next: Mutex::new(Some(interruption)),
            attempts: Mutex::new(Vec::new()),
        }
    }

    // The registered worker commits the allocation marker before calling the adapter.
    pub(super) async fn provision(
        &self,
        request: &RuntimeProvisionRequest,
        effect: impl Future<Output = layer3_adapter::Result<RuntimeHandle>>,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        let mut attempt = ColdAllocationAttempt {
            sandbox_id: request.spec.sandbox_id.clone(),
            allocation_key: request
                .native_allocation_key
                .clone()
                .expect("numbered Create must name its provider allocation"),
            generation: request.generation,
            applied: None,
        };
        let interruption = self.next.lock().unwrap().take();
        if matches!(
            interruption,
            Some(ColdAllocationInterruption::BeforeProviderCall)
        ) {
            self.attempts.lock().unwrap().push(attempt);
            return Err(layer3_adapter::AdapterError::Unavailable(
                "fixture stopped before provider dispatch".into(),
            ));
        }
        let handle = effect.await?;
        attempt.applied = Some(handle.clone());
        self.attempts.lock().unwrap().push(attempt);
        if matches!(
            interruption,
            Some(ColdAllocationInterruption::AfterProviderApply)
        ) {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "fixture dropped the applied provider reply".into(),
            ));
        }
        Ok(handle)
    }

    pub(super) fn attempts(&self) -> Vec<ColdAllocationAttempt> {
        self.attempts.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn create_installs_before_credential_then_builds_workspaces_in_order() {
    let harness = Harness::new(
        vec!["apt-get update".into(), "apt-get install -y git".into()],
        2,
        Duration::from_secs(60),
    )
    .await;
    harness.backend.record_credential_requests();
    let created = harness.create().await;
    assert_eq!(created.status, SandboxStatus::Provisioning);
    let admitted = created.operation_lease().unwrap();
    assert_eq!(admitted.op_kind, MajorOpKind::ProvisionSandbox);
    let active = harness
        .drive_active(&created.id, start_time(&created))
        .await;

    assert_eq!(active.status, SandboxStatus::Active);
    let completed = active.operation_lease().unwrap();
    assert_eq!(completed.op_id, admitted.op_id);
    assert_eq!(completed.originating_fence(), admitted.originating_fence());
    assert!(active.work.lease.is_none());
    assert!(active.credential.delivered);
    assert_eq!(active.credential.key_generation, 1);
    assert!(active.credential.current.is_some());
    assert!(active.credential.pending.is_none());
    assert!(harness
        .credentials
        .material(&created.id, 1)
        .await
        .unwrap()
        .is_some());
    let bootstraps = harness.backend.bootstrap_requests();
    let [(handle, bootstrap)] = bootstraps.as_slice() else {
        panic!("expected one bootstrap for the created runtime");
    };
    assert_eq!(handle.as_str(), active.runtime.as_ref().unwrap().runtime_id);
    assert_eq!(
        bootstrap.request.install.commands,
        ["apt-get update", "apt-get install -y git"]
    );
    assert_eq!(
        bootstrap.request.credential.value.expose(),
        "one-time-secret-1"
    );
    assert_eq!(bootstrap.request.credential.custody_generation, Some(1));
    // Layer 4's proxy_is_absent_during_install_and_binds_after_credential
    // observes the ordering inside the actual v4 receiver.
    assert_eq!(
        harness.actions.snapshot(),
        [
            "mint:1",
            "workspace:0:wkp_worker_0",
            "workspace:1:wkp_worker_1",
        ]
    );
    let binding = active.runtime.as_ref().unwrap();
    let runtime = harness
        .backend
        .snapshot(&RuntimeHandle(binding.runtime_id.clone()))
        .await
        .unwrap();
    assert_eq!(runtime.request.env["PROJECT_MODE"], "integration");
    assert_eq!(
        runtime.request.env["NYXID_ACCESS_TOKEN"],
        layer3_adapter::hosted::PLACEHOLDER_CREDENTIAL
    );
    assert!(runtime.credential_delivered);

    let events = harness
        .store
        .sandbox_events(&created.id, 0, 20)
        .await
        .unwrap();
    assert_eq!(events[0].kind, SandboxEventKind::Created);
    assert_cold_workspace_publication_order(
        &events,
        &bootstrap.request.default_workspace.workspace_id,
    );
}

pub(super) fn assert_cold_workspace_publication_order(
    events: &[layer2_core::sandbox::SandboxEvent],
    default_workspace: &str,
) {
    let mut created_workspace = None;
    let mut ready_workspace = None;
    let mut activated = None;
    for event in events {
        match &event.kind {
            SandboxEventKind::WorkspaceCreated { workspace_id }
                if workspace_id.as_str() == default_workspace =>
            {
                assert!(created_workspace.replace(event.seq).is_none());
            }
            SandboxEventKind::WorkspaceReady {
                workspace_id,
                resolved_commit,
            } if workspace_id.as_str() == default_workspace => {
                assert!(!resolved_commit.is_empty());
                assert!(ready_workspace.replace(event.seq).is_none());
            }
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            } => assert!(activated.replace(event.seq).is_none()),
            _ => {}
        }
    }
    let created_workspace = created_workspace.expect("Bootstrap workspace was recorded");
    let ready_workspace = ready_workspace.expect("Bootstrap workspace became ready");
    let activated = activated.expect("Sandbox became active");
    assert!(created_workspace < ready_workspace && ready_workspace < activated);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worker_pauses_and_revives_a_sandbox_from_its_held_checkpoint() {
    retained::worker_pauses_and_revives_a_sandbox_from_its_held_checkpoint().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worker_updates_a_retained_image_without_installing_again() {
    retained::worker_updates_a_retained_image_without_installing_again().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worker_rejects_unpinned_rotation_target_before_bootstrap_restore() {
    use layer2_core::sandbox::{SandboxRuntimeUpdateError, SandboxRuntimeUpdateService};

    let (store, database, harness, active) =
        super::execution_tests::active_workspace_policy_fixture().await;
    harness.backend.record_workspace_recovery_requests();
    let original = active.runtime.as_ref().unwrap();
    let before = harness.adapter.runtime_inventory().await.unwrap();
    let [boot] = before.as_slice() else {
        panic!("the fenced Create must have bound exactly one runtime");
    };
    assert_eq!(boot.handle.as_str(), original.runtime_id);
    let store = Arc::new(store);
    let pinned = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let service = SandboxRuntimeUpdateService::new(store.clone(), pinned);
    let authority = caller(active.owner.as_str(), [Capability::UseOwnSandboxes]);
    assert!(matches!(
        service.request(&authority, &active.id, "runtime-v3").await,
        Err(SandboxRuntimeUpdateError::TargetChanged)
    ));
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap(), before);
    assert!(harness.backend.workspace_recovery_requests().is_empty());
    database.drop().await.unwrap();
}

#[tokio::test]
async fn restarted_worker_reattaches_before_install_with_a_fence_independent_identity() {
    let harness = Harness::new(vec!["touch installed".into()], 0, Duration::from_secs(60)).await;
    harness.backend.record_credential_requests();
    let created = harness.create().await;
    let admitted = created.operation_lease().unwrap();
    let bootstrap_key = layer2_core::DeterministicKeyTree::new(
        created.id.as_str(),
        &admitted.op_id,
        admitted.originating_fence(),
    )
    .supervisor_operation_key("bootstrap");
    let now = start_time(&created);
    harness.run(&created.id, now).await;
    let mut installing = harness.stored(&created.id).await;
    let revision = installing.revision;
    installing.runtime.as_mut().unwrap().runtime_version =
        CodexSandboxSpec::default().deployment.image.uri;
    installing.revision += 1;
    harness
        .store
        .save_sandbox(revision, installing.clone())
        .await
        .unwrap();
    let expected_runtime = installing.runtime.as_ref().unwrap().runtime_id.clone();

    let restarted: Arc<dyn SandboxAdapter> = Arc::new(CodexAdapter::with_backend(
        harness.backend.clone(),
        CodexSandboxSpec::default(),
    ));
    crate::sandbox::reconciliation::SandboxReconciler::new(
        harness.store.clone(),
        restarted.clone(),
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
    let worker = harness.worker_with_adapter("restarted-worker", restarted);
    assert!(worker.run_one(&created.id, now).await.unwrap());

    let installed = harness.stored(&created.id).await;
    assert_eq!(installed.status, SandboxStatus::Active);
    assert_eq!(installed.credential.key_generation, 1);
    assert!(installed.credential.delivered);
    assert_eq!(
        installed.runtime.as_ref().unwrap().runtime_id,
        expected_runtime
    );
    let bootstraps = harness.backend.bootstrap_requests();
    let [(handle, bootstrap)] = bootstraps.as_slice() else {
        panic!("expected one bootstrap after reattachment");
    };
    assert_eq!(handle.as_str(), expected_runtime);
    assert_eq!(bootstrap.request.rt_op_id, bootstrap_key.as_str());
    assert_eq!(bootstrap.request.install.commands, ["touch installed"]);
    let provenance = bootstrap.provenance.as_ref().unwrap();
    assert_eq!(provenance.originating_fence, admitted.originating_fence());
    assert_eq!(provenance.runtime.sandbox_id, created.id.as_str());
    assert_eq!(provenance.runtime.generation, 1);
    assert_eq!(
        provenance.runtime.boot_id,
        installing.runtime.unwrap().boot_id.unwrap()
    );
}
