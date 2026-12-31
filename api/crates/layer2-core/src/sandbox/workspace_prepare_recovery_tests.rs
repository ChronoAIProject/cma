use crate::sandbox::WorkspaceRecoveryPolicy as _;
use super::*;

async fn fixture() -> (
    Arc<InMemorySandboxStore>,
    Arc<WorkspaceService>,
    Workspace,
    Sandbox,
) {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let parent = sandbox("sbx_recovery", SandboxStatus::Active, vec![], 4);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles);
    let mut workspace = service
        .create_inline(
            &caller("consumer"),
            &parent.id,
            CreateInlineWorkspace {
                source: InlineWorkspaceSource::Empty,
                name: Some("original".into()),
            },
        )
        .await
        .unwrap();
    let revision = workspace.revision;
    workspace.work.execution = Some(ProvisioningExecution::default());
    workspace.work.reset_schedule(NOW.into());
    workspace
        .transition(
            WorkspaceStatus::Failed,
            NOW.into(),
            Some(TypedFailure {
                class: "prepare_failed".into(),
                detail: "original failure".into(),
            }),
        )
        .unwrap();
    store
        .save_workspace(revision, workspace.clone())
        .await
        .unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    (store, service, workspace, parent)
}

async fn seed_historical_recovery(
    store: &InMemorySandboxStore,
    original: &Workspace,
    parent: &Sandbox,
    actor: &Caller,
    key: &str,
) -> Workspace {
    let mut recovered = original.clone();
    recovered
        .admit_prepare_recovery(parent, actor, key, false, false, NOW.into())
        .unwrap();
    store
        .save_workspace(original.revision, recovered.clone())
        .await
        .unwrap();
    recovered
}

#[tokio::test]
async fn prepare_recovery_preserves_original_identity_and_replays_concurrent_requests() {
    let (store, service, original, parent) = fixture().await;
    let owner = caller("consumer");
    let wake = Arc::new(tokio::sync::Notify::new());
    service.attach_prepare_recovery_wake(wake.clone());
    let (one, two) = tokio::join!(
        service.recover_prepare(&owner, &original.id, "first"),
        service.recover_prepare(&owner, &original.id, "first")
    );
    let recovered = one.unwrap();
    assert_eq!(recovered, two.unwrap());
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap(),
        Some(recovered.clone())
    );
    assert_eq!(recovered.revision, original.revision + 1);
    tokio::time::timeout(std::time::Duration::from_secs(1), wake.notified())
        .await
        .unwrap();
    assert_eq!(recovered.id, original.id);
    assert_eq!(recovered.profile, original.profile);
    assert_eq!(recovered.source, original.source);
    assert_eq!(recovered.path, original.path);
    assert_eq!(recovered.created_at, original.created_at);
    assert_eq!(recovered.origin, original.origin);
    assert!(recovered.has_pending_operation());
    assert!(!recovered.is_initial_preparation());
    assert_eq!(recovered.status, WorkspaceStatus::Preparing);
    assert!(recovered.ready_at.is_none());
    assert!(recovered.resolved_commit.is_none());
    assert_eq!(
        recovered
            .work
            .prepare_recovery
            .as_ref()
            .unwrap()
            .attempts
            .len(),
        1
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        parent
    );
    assert_eq!(
        service
            .recover_prepare(&owner, &original.id, "second")
            .await
            .unwrap_err(),
        WorkspaceServiceError::RecoveryConflict
    );
}

#[tokio::test]
async fn prepare_recovery_preserves_repository_snapshot_request_and_refuses_changed_source() {
    let (store, service, mut original, parent) = fixture().await;
    let revision = original.revision;
    let url = "https://github.com/example/original".to_string();
    let reference = Some("release".to_string());
    original.profile.content.location = crate::profiles::WorkspaceLocation::RepositorySnapshot {
        connection_id: None,
        url: url.clone(),
        reference: reference.clone(),
    };
    original.profile.digest = crate::profiles::content_digest(&original.profile.content).unwrap();
    original.source = WorkspaceSource::RepositorySnapshot {
        url: url.clone(),
        reference: reference.clone(),
        source_commit: None,
    };
    original.revision += 1;
    store
        .save_workspace(revision, original.clone())
        .await
        .unwrap();
    let owner = caller("consumer");
    let historical = seed_historical_recovery(&store, &original, &parent, &owner, "snapshot").await;
    let recovered = service
        .recover_prepare(&owner, &original.id, "snapshot")
        .await
        .unwrap();
    assert_eq!(recovered, historical);
    let request = &recovered.work.prepare_recovery.as_ref().unwrap().original;
    assert_eq!(
        request.source,
        layer3_adapter::WorkspaceSource::RepositorySnapshot { url, reference }
    );
    assert!(request.has_valid_sha256());
    assert_eq!(request, &original.original_prepare_request().unwrap());
    assert_eq!(recovered.source, original.source);
    assert_eq!(
        service
            .recover_prepare(&caller("consumer"), &original.id, "snapshot")
            .await
            .unwrap(),
        recovered
    );
    for pinned in [false, true] {
        let mut changed = recovered.clone();
        let WorkspaceSource::RepositorySnapshot {
            reference,
            source_commit,
            ..
        } = &mut changed.source
        else {
            unreachable!()
        };
        if pinned {
            *source_commit = Some("a".repeat(40));
        } else {
            *reference = Some("different".into());
        }
        assert_eq!(
            changed.validate_prepare_recovery_binding(),
            Err(SandboxStoreError::WorkspaceRecoveryConflict)
        );
    }
    let mut completed = recovered.clone();
    let WorkspaceSource::RepositorySnapshot { source_commit, .. } = &mut completed.source else {
        unreachable!()
    };
    *source_commit = Some("b".repeat(40));
    completed.record_resolved_commit("c".repeat(40)).unwrap();
    completed.work.reset_schedule(NOW.into());
    completed.work.prepare_recovery.as_mut().unwrap().attempts[0].completion =
        Some(WorkspacePrepareRecoveryCompletion {
            prepared: layer3_adapter::WorkspaceReceipt {
                operation_id: "snapshot".into(),
                request_sha256: "a".repeat(64),
                workspace_id: original.id.to_string(),
                name: original.name.clone(),
                path: original.path.clone(),
                resolved_commit: "c".repeat(40),
                source_commit: Some("b".repeat(40)),
            },
            preserved_path: "/home/cma/recovery-original".into(),
            original_journal_sha256: "d".repeat(64),
        });
    completed.validate_prepare_recovery_binding().unwrap();
    let completion_revision = completed.revision;
    completed.revision += 1;
    store
        .save_workspace(completion_revision, completed.clone())
        .await
        .unwrap();
    assert_eq!(
        service
            .recover_prepare(&caller("consumer"), &original.id, "snapshot")
            .await
            .unwrap(),
        completed
    );
    let WorkspaceSource::RepositorySnapshot { source_commit, .. } = &mut completed.source else {
        unreachable!()
    };
    *source_commit = Some("e".repeat(40));
    assert_eq!(
        completed.validate_prepare_recovery_binding(),
        Err(SandboxStoreError::WorkspaceRecoveryConflict)
    );
}

#[tokio::test]
async fn prepare_recovery_replays_audited_admin_and_refuses_other_actors() {
    let (store, service, original, parent) = fixture().await;
    assert_eq!(
        service
            .recover_prepare(&caller("foreign"), &original.id, "foreign")
            .await
            .unwrap_err(),
        WorkspaceServiceError::NotFound
    );
    let denied = Caller::new(SubjectId("consumer".into()), Authorization::new([]));
    assert_eq!(
        service
            .recover_prepare(&denied, &original.id, "denied")
            .await
            .unwrap_err(),
        WorkspaceServiceError::Forbidden
    );
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap().unwrap(),
        original
    );
    let admin = Caller::new(
        SubjectId("operator".into()),
        Authorization::new([Capability::ControlAnySandbox]),
    );
    let historical = seed_historical_recovery(&store, &original, &parent, &admin, "admin").await;
    let recovered = service
        .recover_prepare(&admin, &original.id, "admin")
        .await
        .unwrap();
    assert_eq!(recovered, historical);
    assert_eq!(
        service
            .recover_prepare(&caller("consumer"), &original.id, "admin")
            .await,
        Err(WorkspaceServiceError::RecoveryConflict)
    );
    assert_eq!(recovered.owner, original.owner);
    assert_eq!(
        recovered.work.prepare_recovery.unwrap().attempts[0].requested_by,
        admin.subject
    );
}

#[tokio::test]
async fn prepare_recovery_replays_each_attempt_and_readmits_after_confirmed_failure() {
    let (store, service, original, parent) = fixture().await;
    let owner = caller("consumer");
    let mut failed = seed_historical_recovery(&store, &original, &parent, &owner, "first").await;
    let revision = failed.revision;
    let failure = TypedFailure {
        class: "prepare_failed".into(),
        detail: "terminal".into(),
    };
    failed.work.prepare_recovery.as_mut().unwrap().attempts[0].failed = Some(failure.clone());
    failed.work.reset_schedule(NOW.into());
    failed
        .transition(WorkspaceStatus::Failed, NOW.into(), Some(failure))
        .unwrap();
    store
        .save_workspace(revision, failed.clone())
        .await
        .unwrap();
    assert_eq!(
        service
            .recover_prepare(&owner, &original.id, "first")
            .await
            .unwrap(),
        failed
    );
    let second = service
        .recover_prepare(&owner, &original.id, "second")
        .await
        .unwrap();
    assert_eq!(second.status, WorkspaceStatus::Preparing);
    assert_eq!(second.revision, failed.revision + 1);
    assert_eq!(
        service
            .recover_prepare(&owner, &original.id, "second")
            .await
            .unwrap(),
        second
    );
    let attempts = &second.work.prepare_recovery.as_ref().unwrap().attempts;
    assert_eq!(attempts.len(), 2);
    assert!(attempts[0].failed.is_some());
    assert!(attempts[1].failed.is_none());
    assert_eq!(attempts[1].original_failure, failed.failed.unwrap());
    assert_eq!(
        service.recover_prepare(&owner, &original.id, "third").await,
        Err(WorkspaceServiceError::RecoveryConflict)
    );
    assert_eq!(
        service
            .recover_prepare(&owner, &original.id, "first")
            .await
            .unwrap(),
        second
    );
}

#[tokio::test]
async fn prepare_recovery_refuses_used_changed_or_pending_authority_without_mutation() {
    let (_, _, original, parent) = fixture().await;
    let owner = caller("consumer");
    let changes: [fn(&mut Workspace); 7] = [
        |w| w.ready_at = Some(NOW.into()),
        |w| w.resolved_commit = Some("a".repeat(40)),
        |w| w.next_worktree_number = 2,
        |w| w.removed_at = Some(NOW.into()),
        |w| {
            w.work.lease = Some(WorkspaceWorkLease {
                holder: "fixture-worker".into(),
                fence: 1,
                expires_at: "2026-09-05T00:01:00Z".into(),
            });
        },
        |w| w.profile.digest = "changed".into(),
        |w| w.work.execution = None,
    ];
    for change in changes {
        let mut workspace = original.clone();
        change(&mut workspace);
        let before = workspace.clone();
        assert!(workspace
            .admit_prepare_recovery(&parent, &owner, "first", false, false, NOW.into())
            .is_err());
        assert_eq!(workspace, before);
    }
    for (agents, worktrees) in [(true, false), (false, true)] {
        let mut workspace = original.clone();
        assert!(workspace
            .admit_prepare_recovery(&parent, &owner, "first", agents, worktrees, NOW.into())
            .is_err());
        assert_eq!(workspace, original);
    }
    let mut pending = parent.clone();
    pending.status = SandboxStatus::Pausing;
    let mut workspace = original.clone();
    assert!(workspace
        .admit_prepare_recovery(&pending, &owner, "first", false, false, NOW.into())
        .is_err());
    let mut admitted = original.clone();
    admitted
        .admit_prepare_recovery(&parent, &owner, "first", false, false, NOW.into())
        .unwrap();
    admitted.source = WorkspaceSource::GitRepository {
        url: "https://example.org/other.git".into(),
        reference: None,
    };
    assert!(admitted
        .admit_prepare_recovery(&parent, &owner, "first", false, false, NOW.into())
        .is_err());
}
