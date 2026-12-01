use std::sync::Arc;

use crate::profiles::store::InMemoryProfileStore;
use crate::profiles::{
    content_digest, AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
    WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::store::{
    InMemorySandboxStore, SandboxStore, WorkspaceAdmission, WorkspaceAdmissionKind,
    WorkspaceAdmissionStore, WorkspaceStore, WorkspaceWorkerStore,
};
use crate::sandbox::{
    RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxCredentialState, SandboxLimits,
    SandboxOrigin, SandboxSignInState, SandboxStatus, SandboxWorkState, TypedFailure, Workspace,
    WorkspaceOrigin, WorkspaceService, WorkspaceServiceError, WorkspaceSource, WorkspaceStatus,
    WorkspaceWorkState,
};
use crate::{
    Authorization, Caller, Capability, SandboxId, SandboxProfileId, SubjectId, WorkspaceId,
    WorkspaceProfileId,
};

const NOW: &str = "2026-09-05T00:00:00Z";

fn owner_caller() -> Caller {
    Caller {
        subject: SubjectId("owner".into()),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    }
}

fn sandbox(id: &str, status: SandboxStatus) -> Sandbox {
    Sandbox {
        id: SandboxId(id.into()),
        owner: SubjectId("owner".into()),
        name: "paused-sbx".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_paused".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: status == SandboxStatus::Active,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

fn workspace(parent: &Sandbox, id: &str, name: &str, status: WorkspaceStatus) -> Workspace {
    let content = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory { name: name.into() },
        name: name.into(),
        setup_commands: vec![],
        agent_profiles: vec![],
    };
    let digest = content_digest(&content).unwrap();
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_paused".into()),
            revision: 1,
            digest,
            content,
        },
        name: name.into(),
        path: format!("/home/cma/{name}"),
        source: WorkspaceSource::Empty,
        resolved_commit: (status == WorkspaceStatus::Ready).then(|| "c".repeat(40)),
        status,
        work: if status == WorkspaceStatus::Preparing {
            WorkspaceWorkState::pending(NOW.into())
        } else {
            WorkspaceWorkState::settled(NOW.into())
        },
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: (status == WorkspaceStatus::Ready).then(|| NOW.into()),
        failed: (status == WorkspaceStatus::Failed).then(|| TypedFailure {
            class: Workspace::REMOVAL_SANDBOX_PAUSED_CLASS.into(),
            detail: Workspace::PAUSED_REMOVAL_RECOVERY.into(),
        }),
        removed_at: None,
        revision: 1,
    }
}

#[tokio::test]
async fn remove_refuses_paused_and_pausing_parent_without_mutating_sandbox_or_workspaces() {
    for status in [SandboxStatus::Paused, SandboxStatus::Pausing] {
        let store = Arc::new(InMemorySandboxStore::default());
        let profiles = Arc::new(InMemoryProfileStore::default());
        let service = WorkspaceService::new(store.clone(), profiles);
        let parent = sandbox("sbx_paused", status);
        let target = workspace(&parent, "wks_target", "target", WorkspaceStatus::Ready);
        let sibling = workspace(&parent, "wks_sibling", "sibling", WorkspaceStatus::Ready);
        store.create_sandbox(parent.clone()).await.unwrap();
        store.create_workspace(target.clone()).await.unwrap();
        store.create_workspace(sibling.clone()).await.unwrap();

        let error = service
            .remove(&owner_caller(), &target.id)
            .await
            .unwrap_err();
        if status == SandboxStatus::Pausing {
            assert_eq!(error, WorkspaceServiceError::RemovalSandboxPaused);
            assert_eq!(error.to_string(), Workspace::PAUSED_REMOVAL_RECOVERY);
        } else {
            assert_eq!(error, WorkspaceServiceError::SandboxNotReady);
        }
        assert_eq!(error.code(), "sandbox_not_ready");

        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
        assert_eq!(store.get_workspace(&target.id).await.unwrap(), Some(target));
        assert_eq!(
            store.get_workspace(&sibling.id).await.unwrap(),
            Some(sibling)
        );
    }
}

#[tokio::test]
async fn workspace_work_cutover_preserves_removed_lineage_and_final_fence() {
    use crate::sandbox::store::SandboxEventStore;
    use crate::sandbox::{SandboxEventKind, SandboxHome};
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let store = Arc::new(InMemorySandboxStore::default());
    let service = WorkspaceService::new(store.clone(), Arc::new(InMemoryProfileStore::default()));
    let mut parent = sandbox("sbx_workspace_removal", SandboxStatus::Active);
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-disk".into(),
        storage_generation: "fixture-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-image".into(),
        bound_at: NOW.into(),
        provision_generation: Some(1),
        boot_id: Some("b".repeat(32)),
    });
    let original = workspace(&parent, "wks_retained", "retained", WorkspaceStatus::Ready);
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(original.clone()).await.unwrap();

    let owner = owner_caller();
    let removing = service.remove(&owner, &original.id).await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert!(!removing.work.is_settled());
    let at = removing.work.ready_at.clone();
    let claimed = store
        .claim_workspace_work(
            &original.id,
            "worker",
            at.clone(),
            "9999-01-01T00:00:00Z".into(),
        )
        .await
        .unwrap()
        .unwrap();
    let fence = claimed.work.last_fence().unwrap();
    assert!(claimed.work.owns("worker", fence));
    let (lease, origin) = store.workspace_operation(&claimed).await.unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(
        lease.op_id,
        format!("workspace:{}:remove:{}", original.id, removing.revision)
    );
    assert!(origin > 0 && origin < lease.op_fence);
    store
        .pin_workspace_effect_target(&claimed, &lease, &parent, &[])
        .await
        .unwrap();
    let mut stale = lease.clone();
    stale.op_fence = origin;
    assert!(store
        .publish_workspace_removal(&claimed, &parent, &stale, &at)
        .await
        .is_err());
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap(),
        Some(claimed.clone())
    );
    let removed = store
        .publish_workspace_removal(&claimed, &parent, &lease, &at)
        .await
        .unwrap();

    let replayed = service.remove(&owner, &original.id).await.unwrap();
    assert_eq!(replayed, removed);
    assert_eq!(replayed.sandbox_id, parent.id);
    assert_eq!(replayed.owner, original.owner);
    assert_eq!(replayed.profile, original.profile);
    assert_eq!(replayed.path, original.path);
    assert_eq!(replayed.resolved_commit, original.resolved_commit);
    assert_eq!(replayed.removed_at.as_deref(), Some(at.as_str()));
    assert!(replayed.work.is_settled());
    assert_eq!(replayed.work.last_fence(), Some(fence));
    assert!(store.workspace_operation(&replayed).await.is_err());
    assert!(store
        .claim_workspace_work(&original.id, "successor", at, "9999-01-01T00:00:00Z".into())
        .await
        .unwrap()
        .is_none());
    let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind
                == (SandboxEventKind::WorkspaceRemoved {
                    workspace_id: original.id.clone(),
                }))
            .count(),
        1
    );
}

#[tokio::test]
async fn remove_maps_rotating_and_checkpoint_capture_to_sandbox_not_ready() {
    for rotating in [true, false] {
        let store = Arc::new(InMemorySandboxStore::default());
        let profiles = Arc::new(InMemoryProfileStore::default());
        let service = WorkspaceService::new(store.clone(), profiles);
        let mut parent = sandbox(
            "sbx_busy",
            if rotating {
                SandboxStatus::Rotating
            } else {
                SandboxStatus::Active
            },
        );
        if !rotating {
            parent.runtime = Some(RuntimeBinding {
                boot_id: None,
                runtime_id: "rt_busy".into(),
                runtime_version: "img:v1".into(),
                provision_generation: Some(1),
                bound_at: NOW.into(),
            });
            parent.lifecycle.runtime_generation_high_water = 1;
            parent.credential.current = Some(SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: "key-1".into(),
                provider_state_version: 1,
                issued_at: NOW.into(),
                expires_at: "2026-10-05T00:00:00Z".into(),
                grant_fingerprint: "a".repeat(64),
            });
            parent.begin_checkpoint_capture(NOW.into()).unwrap();
            parent.revision = 1;
        }
        let target = workspace(&parent, "wks_busy", "busy", WorkspaceStatus::Ready);
        store.create_sandbox(parent).await.unwrap();
        store.create_workspace(target.clone()).await.unwrap();

        let error = service
            .remove(&owner_caller(), &target.id)
            .await
            .unwrap_err();
        assert_eq!(error, WorkspaceServiceError::SandboxNotReady);
        assert_eq!(error.code(), "sandbox_not_ready");
        assert_eq!(store.get_workspace(&target.id).await.unwrap(), Some(target));
    }
}

#[tokio::test]
async fn failed_removal_keeps_name_reserved_rejects_prepare_recovery_and_retries_after_resume() {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let service = WorkspaceService::new(store.clone(), profiles);
    let mut parent = sandbox("sbx_retry", SandboxStatus::Paused);
    let mut failed = workspace(&parent, "wks_failed", "reserved", WorkspaceStatus::Failed);
    failed.work.execution = Some(Default::default());
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(failed.clone()).await.unwrap();

    // Offline removal needs a retained Home receipt. Refusal leaves the removal failure intact.
    assert_eq!(
        service.remove(&owner_caller(), &failed.id).await,
        Err(WorkspaceServiceError::SandboxNotReady)
    );
    assert_eq!(
        store.get_workspace(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    let duplicate = workspace(&parent, "wks_dup", "reserved", WorkspaceStatus::Preparing);
    assert_eq!(
        store
            .admit_workspace(WorkspaceAdmission {
                binding: None,
                workspace: duplicate.clone(),
                kind: WorkspaceAdmissionKind::Manual,
                event_at: NOW.into(),
            })
            .await,
        Err(crate::sandbox::SandboxStoreError::WorkspaceNameConflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Paused
    );

    // Resume parent to Active.
    parent.status = SandboxStatus::Active;
    parent.credential.delivered = true;
    parent.revision = 2;
    store.save_sandbox(1, parent.clone()).await.unwrap();

    // Prepare recovery must not resurrect a removal-failed workspace.
    assert_eq!(
        service
            .recover_prepare(&owner_caller(), &failed.id, "op-1")
            .await,
        Err(WorkspaceServiceError::RecoveryConflict)
    );
    // Name remains reserved while Active until removal completes.
    assert_eq!(
        store
            .admit_workspace(WorkspaceAdmission {
                binding: None,
                workspace: duplicate,
                kind: WorkspaceAdmissionKind::Manual,
                event_at: NOW.into(),
            })
            .await,
        Err(crate::sandbox::SandboxStoreError::WorkspaceNameConflict)
    );

    // Retrying Delete workspace re-admits Removing cleanly.
    let removing = service.remove(&owner_caller(), &failed.id).await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert!(removing.failed.is_none());
    assert!(removing.removed_at.is_none());
    let claimed = store
        .claim_workspace_work(
            &removing.id,
            "worker",
            removing.work.ready_at.clone(),
            "9999-01-01T00:00:00Z".into(),
        )
        .await
        .unwrap()
        .unwrap();
    let (lease, _) = store.workspace_operation(&claimed).await.unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(
        lease.op_id,
        format!("workspace:{}:remove:{}", removing.id, removing.revision)
    );
}
