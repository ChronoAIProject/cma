use super::credential_fixture::BlockingCredentials;
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::WorkspaceStore as _;
use layer2_core::sandbox::{WorkspaceOrigin, WorkspaceStatus};
use layer3_adapter::hosted::HostedMutation;
use layer3_adapter::RuntimeProvisionRequest;
use std::future::Future;
use std::sync::Mutex;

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
    assert_eq!(harness.actions.snapshot(), ["mint:1"]);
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
    let page = harness
        .store
        .list_workspaces(&created.id, &PageRequest::default())
        .await
        .unwrap();
    assert!(page.next.is_none());
    assert_eq!(page.items.len(), 2);
    let keys = layer2_core::DeterministicKeyTree::new(
        created.id.as_str(),
        &admitted.op_id,
        admitted.originating_fence(),
    );
    let default_id = format!("wks_{}", keys.supervisor_operation_key("default-workspace"));
    let additional_id = format!(
        "wks_{}",
        keys.supervisor_operation_key("profile-workspace-1")
    );
    assert_eq!(bootstrap.request.default_workspace.workspace_id, default_id);
    let find_workspace = |id: &str| {
        page.items
            .iter()
            .find(|workspace| workspace.id.as_str() == id)
            .expect("published profile Workspace")
    };
    let default = find_workspace(default_id.as_str());
    let additional = find_workspace(additional_id.as_str());
    for (index, workspace) in [(0, default), (1, additional)] {
        let profile = &created.profile.content.workspace_profiles[usize::from(index)];
        assert_eq!(workspace.sandbox_id, created.id);
        assert_eq!(workspace.owner, created.owner);
        assert_eq!(workspace.profile.id, profile.id);
        assert_eq!(workspace.profile.revision, profile.revision);
        assert_eq!(workspace.origin, WorkspaceOrigin::SandboxProfile { index });
    }
    assert_eq!(default.status, WorkspaceStatus::Ready);
    assert_eq!(additional.status, WorkspaceStatus::Preparing);
    let pending = additional.operation_lease().unwrap();
    assert_eq!(pending.op_kind, MajorOpKind::CreateWorkspace);
    assert_eq!(pending.phase, OpExecPhase::Executing);

    let mut published = events
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                SandboxEventKind::WorkspaceCreated { .. }
                    | SandboxEventKind::WorkspaceReady { .. }
                    | SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Provisioning,
                        to: SandboxStatus::Active,
                    }
            )
        })
        .map(|event| &event.kind);
    assert_eq!(
        published.next(),
        Some(&SandboxEventKind::WorkspaceCreated {
            workspace_id: default.id.clone()
        })
    );
    assert!(matches!(
        published.next(),
        Some(SandboxEventKind::WorkspaceReady { workspace_id, resolved_commit })
            if workspace_id == &default.id && !resolved_commit.is_empty()
    ));
    assert_eq!(
        published.next(),
        Some(&SandboxEventKind::WorkspaceCreated {
            workspace_id: additional.id.clone()
        })
    );
    assert_eq!(
        published.next(),
        Some(&SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active,
        }),
    );
    assert!(published.next().is_none());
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
async fn worker_pauses_and_revives_a_sandbox_from_its_held_checkpoint() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    harness.backend.record_workspace_recovery_requests();
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let old_runtime = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    let pause_at = now + Duration::from_secs(1);
    harness
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(pause_at),
            Some("inactive".into()),
        ))
        .await
        .unwrap();

    for _ in 0..4 {
        harness.run(&active.id, pause_at).await;
    }
    let paused = harness.stored(&active.id).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert!(paused.work.lease.is_none());
    assert_eq!(
        paused.operation_lease().unwrap().op_kind,
        MajorOpKind::PauseSandbox
    );
    assert_eq!(
        paused
            .lifecycle
            .checkpoints
            .latest
            .as_ref()
            .unwrap()
            .conversations,
        []
    );
    assert!(harness.backend.snapshot(&old_runtime).await.is_err());

    let revive_at = pause_at + Duration::from_secs(1);
    harness
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            rfc3339_at(revive_at),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    for _ in 0..8 {
        harness.run(&paused.id, revive_at).await;
    }
    let revived = harness.stored(&paused.id).await;
    assert_eq!(revived.status, SandboxStatus::Active);
    assert!(revived.work.lease.is_none());
    assert_eq!(
        revived.operation_lease().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    assert!(revived.lifecycle.paused_notice.is_none());
    assert_ne!(revived.runtime.as_ref().unwrap().runtime_id, old_runtime.0);
    assert_eq!(
        revived.runtime.as_ref().unwrap().runtime_version,
        runtime_image()
    );
    assert!(harness
        .credentials
        .material(&revived.id, 1)
        .await
        .unwrap()
        .is_some());
    let requests = harness.backend.workspace_recovery_requests();
    let [(handle, HostedMutation::RestoreAndReopen(restore))] = requests.as_slice() else {
        panic!("expected one combined restore and reopen request");
    };
    assert_eq!(
        handle.as_str(),
        revived.runtime.as_ref().unwrap().runtime_id
    );
    assert!(restore.request.agents.is_empty());
}

#[tokio::test]
async fn worker_updates_a_retained_image_without_installing_again() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    harness.backend.record_credential_requests();
    harness.backend.record_workspace_recovery_requests();
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let original = active.runtime.as_ref().unwrap();
    let before = harness.backend.bootstrap_requests().len();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let expected_revision = active.revision;
    let rotation_at = now + Duration::from_secs(1);
    let rotating = admit_fixture_image_update(&active, &target, rotation_at);
    let admitted = rotating.in_flight_operation().unwrap().clone();
    harness
        .store
        .save_sandbox(expected_revision, rotating)
        .await
        .unwrap();

    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = target.clone();
    let worker = harness.worker_with_adapter(
        "rotation-worker",
        Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec)),
    );
    for _ in 0..11 {
        if harness.stored(&active.id).await.status == SandboxStatus::Active {
            break;
        }
        assert!(worker.run_one(&active.id, rotation_at).await.unwrap());
    }
    let rotated = harness.stored(&active.id).await;
    assert_eq!(rotated.status, SandboxStatus::Active);
    assert_eq!(rotated.lifecycle.rotation.rotations, 1);
    assert_eq!(rotated.lifecycle.home, active.lifecycle.home);
    assert!(rotated.in_flight_operation().is_none());
    let settled = rotated.operation_lease().unwrap();
    assert_eq!(settled.op_id, admitted.op_id);
    assert_eq!(settled.originating_fence(), admitted.originating_fence());
    let successor = rotated.runtime.as_ref().unwrap();
    assert_ne!(successor.boot_id, original.boot_id);
    assert!(successor.provision_generation.unwrap() > original.provision_generation.unwrap());
    assert_eq!(successor.runtime_version, target);
    assert_eq!(harness.backend.bootstrap_requests().len(), before);
    let requests = harness.backend.workspace_recovery_requests();
    let [(handle, HostedMutation::RestoreAndReopen(_))] = requests.as_slice() else {
        panic!("expected one restore for the successor runtime");
    };
    assert_eq!(
        handle.as_str(),
        rotated.runtime.as_ref().unwrap().runtime_id
    );
}

#[tokio::test]
async fn worker_rejects_unpinned_rotation_target_before_bootstrap_restore() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    harness.backend.record_workspace_recovery_requests();
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let rotation_at = now + Duration::from_secs(1);
    let rotating = admit_fixture_image_update(&active, "runtime-v3", rotation_at);
    harness
        .store
        .save_sandbox(active.revision, rotating)
        .await
        .unwrap();
    let worker = harness.worker_with_adapter(
        "rotation-worker",
        Arc::new(CodexAdapter::with_backend(
            harness.backend.clone(),
            CodexSandboxSpec::default(),
        )),
    );
    for _ in 0..6 {
        assert!(worker.run_one(&active.id, rotation_at).await.unwrap());
    }
    let failed = harness.stored(&active.id).await;
    assert_eq!(failed.status, SandboxStatus::Failed);
    let failure = failed.failure.as_ref().unwrap();
    assert_eq!(failure.class, "provisioning_failed");
    assert_eq!(failure.detail, "runtime rejected the lifecycle operation");
    assert!(failed.runtime.is_none());
    assert!(!harness
        .backend
        .workspace_recovery_requests()
        .iter()
        .any(|(_, request)| matches!(request, HostedMutation::RestoreAndReopen(_))));
}

fn admit_fixture_image_update(active: &Sandbox, target: &str, at: SystemTime) -> Sandbox {
    let at_ms = i64::try_from(
        at.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        active.operation_lease(),
        format!("fixture-image-update:{}", active.id),
        MajorOpKind::UpdateSandboxImage,
        "rotation-worker".into(),
        at_ms,
    )
    .unwrap();
    let at = rfc3339_at(at);
    let mut rotating = active.clone();
    assert!(rotating
        .request_runtime_update(target.to_owned(), false, at.clone())
        .unwrap());
    rotating
        .begin_image_rotation(target.to_owned(), at, lease.clone())
        .unwrap();
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(rotating.in_flight_operation(), Some(&lease));
    assert_eq!(rotating.admitted_runtime_update_target(), Some(target));
    rotating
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
    let blocked = BlockingCredentials::new(harness.credentials.clone());
    let original = harness.worker_with("worker-a", blocked.clone(), Duration::from_secs(60));
    let id = created.id.clone();
    let attempt = tokio::spawn(async move { original.run_one(&id, now).await });
    tokio::time::timeout(Duration::from_secs(2), blocked.entered.notified())
        .await
        .expect("original Create entered credential issuance");
    let installing = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let stored = harness.stored(&created.id).await;
            if stored.runtime.is_some() {
                break stored;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("original Create persisted the exact runtime before Bootstrap");
    assert!(harness.backend.bootstrap_requests().is_empty());
    attempt.abort();
    assert!(attempt.await.unwrap_err().is_cancelled());
    let expected_runtime = installing.runtime.as_ref().unwrap().runtime_id.clone();
    let lease = installing.in_flight_operation().unwrap();
    assert_eq!(lease.op_id, admitted.op_id);
    let takeover_at = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(lease.lease_until_ms).unwrap());

    let restarted: Arc<dyn SandboxAdapter> =
        Arc::new(harness.adapter_with_hosted_backend(Arc::new(harness.backend.clone())));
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
    assert!(worker.run_one(&created.id, takeover_at).await.unwrap());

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
    assert!(bootstrap.authority_fence > lease.op_fence);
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
