use cma_sandbox_ops::workspace_worker::{
    workspace_settlement::{record_failed_preparation_attempt, repository_preparation_evidence},
    workspace_settlement_rules::{
        workspace_failure_action, workspace_retry_revision, WorkspaceFailureAction,
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError, TypedFailure, WorkspacePrepareRecovery,
    WorkspacePrepareRecoveryAttempt, WorkspacePrepareRecoveryCompletion, WorkspaceSource,
    WorkspaceStatus,
};
use layer3_adapter::{
    WorkspaceReceipt, WorkspaceRequest, WorkspaceSource as RuntimeWorkspaceSource,
};

use super::{runtime_authority_fixture, worker_custody::workspace_fixture};

#[test]
fn terminal_repository_evidence_requires_the_current_initial_runtime() {
    let (mut sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    let class = "repository_ref_not_found";
    assert!(repository_preparation_evidence(&workspace, &sandbox, class, false).is_none());

    workspace.source = WorkspaceSource::PublicRepositorySnapshot {
        url: "https://github.com/example/project".into(),
        commit: "a".repeat(40),
        source_commit: None,
    };
    let evidence = repository_preparation_evidence(&workspace, &sandbox, class, false).unwrap();
    assert_eq!(evidence.binding.runtime_id, "runtime-old");
    assert_eq!(evidence.generation, 1);
    assert_eq!(evidence.key_generation, 1);
    assert!(repository_preparation_evidence(&workspace, &sandbox, class, true).is_none());
    assert!(repository_preparation_evidence(&workspace, &sandbox, "unrelated", false).is_none());

    workspace.resolved_commit = Some("a".repeat(40));
    assert!(repository_preparation_evidence(&workspace, &sandbox, class, false).is_none());
    workspace.resolved_commit = None;
    workspace.status = WorkspaceStatus::Ready;
    assert!(repository_preparation_evidence(&workspace, &sandbox, class, false).is_none());
    workspace.status = WorkspaceStatus::Preparing;
    workspace.source = WorkspaceSource::GitRepository {
        url: "https://github.com/example/project".into(),
        reference: Some("a".repeat(40)),
    };
    assert!(repository_preparation_evidence(&workspace, &sandbox, class, false).is_none());
    workspace.source = WorkspaceSource::RepositorySnapshot {
        url: "https://github.com/example/project".into(),
        reference: Some("a".repeat(40)),
        source_commit: None,
    };
    assert_eq!(
        repository_preparation_evidence(&workspace, &sandbox, class, false)
            .unwrap()
            .generation,
        1
    );

    sandbox.lifecycle.runtime_generation_high_water = 2;
    assert!(repository_preparation_evidence(&workspace, &sandbox, class, false).is_none());
}

#[test]
fn only_a_pending_preparation_attempt_records_terminal_failure() {
    let (sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    let failure = TypedFailure {
        class: "repository_source_invalid".into(),
        detail: "saved failure detail".into(),
    };
    assert!(record_failed_preparation_attempt(&mut workspace, &failure).is_ok());
    workspace.work.prepare_recovery = Some(Box::new(WorkspacePrepareRecovery {
        binding_sha256: "b".repeat(64),
        original: WorkspaceRequest::new(
            "workspace:workspace-original:prepare:v1",
            "workspace-original",
            "project",
            RuntimeWorkspaceSource::Init,
        ),
        attempts: Vec::new(),
    }));
    assert!(matches!(
        record_failed_preparation_attempt(&mut workspace, &failure),
        Err(SandboxStoreError::WorkspaceRecoveryConflict),
    ));
    workspace
        .work
        .prepare_recovery
        .as_mut()
        .unwrap()
        .attempts
        .push(WorkspacePrepareRecoveryAttempt {
            operation_id: "retry-prepare".into(),
            requested_by: workspace.owner.clone(),
            admitted_at: workspace.created_at.clone(),
            original_failure: failure.clone(),
            failed: None,
            completion: None,
            initialized_source_commit: None,
            observations: None,
        });
    assert!(record_failed_preparation_attempt(&mut workspace, &failure).is_ok());
    let attempt = &workspace.work.prepare_recovery.as_ref().unwrap().attempts[0];
    assert_eq!(attempt.failed.as_ref(), Some(&failure));
    assert!(attempt.completion.is_none());
    assert!(matches!(
        record_failed_preparation_attempt(&mut workspace, &failure),
        Err(SandboxStoreError::WorkspaceRecoveryConflict),
    ));
    let attempt = workspace
        .work
        .prepare_recovery
        .as_mut()
        .unwrap()
        .attempts
        .last_mut()
        .unwrap();
    attempt.failed = None;
    attempt.completion = Some(WorkspacePrepareRecoveryCompletion {
        prepared: WorkspaceReceipt {
            operation_id: "prepare".into(),
            request_sha256: "b".repeat(64),
            workspace_id: workspace.id.to_string(),
            name: workspace.name.clone(),
            path: workspace.path.clone(),
            resolved_commit: "a".repeat(40),
            source_commit: None,
        },
        preserved_path: workspace.path.clone(),
        original_journal_sha256: "b".repeat(64),
    });
    assert!(matches!(
        record_failed_preparation_attempt(&mut workspace, &failure),
        Err(SandboxStoreError::WorkspaceRecoveryConflict),
    ));
    assert!(
        workspace.work.prepare_recovery.as_ref().unwrap().attempts[0]
            .failed
            .is_none()
    );
    let completed = workspace.work.prepare_recovery.as_ref().unwrap().attempts[0].clone();
    let mut pending = completed.clone();
    pending.operation_id = "retry-last".into();
    pending.completion = None;
    workspace
        .work
        .prepare_recovery
        .as_mut()
        .unwrap()
        .attempts
        .push(pending);
    assert!(record_failed_preparation_attempt(&mut workspace, &failure).is_ok());
    let attempts = &mut workspace.work.prepare_recovery.as_mut().unwrap().attempts;
    assert_eq!(attempts[0], completed);
    assert_eq!(attempts[1].failed.as_ref(), Some(&failure));

    attempts.swap(0, 1);
    attempts[0].failed = None;
    let before = attempts.clone();
    assert!(matches!(
        record_failed_preparation_attempt(&mut workspace, &failure),
        Err(SandboxStoreError::WorkspaceRecoveryConflict),
    ));
    assert_eq!(
        workspace.work.prepare_recovery.as_ref().unwrap().attempts,
        before
    );

    workspace.status = WorkspaceStatus::Removing;
    assert!(record_failed_preparation_attempt(&mut workspace, &failure).is_ok());
}

#[test]
fn custody_deferral_only_delays_retryable_failure() {
    assert_eq!(
        workspace_failure_action(false, true),
        WorkspaceFailureAction::Settle
    );
    assert_eq!(
        workspace_failure_action(true, false),
        WorkspaceFailureAction::Retry
    );
    assert_eq!(
        workspace_failure_action(true, true),
        WorkspaceFailureAction::WaitForCustody
    );
}

#[test]
fn settlement_retry_advances_exactly_one_revision() {
    assert_eq!(workspace_retry_revision(8), Some(9));
    assert_eq!(workspace_retry_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(workspace_retry_revision(u64::MAX), None);
}

#[tokio::test]
async fn settlement_driver_keeps_retry_and_terminal_custody() {
    use cma_sandbox_ops::workspace_worker::{
        config::WorkspaceWorkerConfig,
        failure_settlement::{settle_workspace_failure, FailureSettlement},
    };
    use layer2_core::{
        rfc3339_at,
        sandbox::{
            store::{
                InMemorySandboxStore, SandboxEventStore, SandboxStore, WorkspaceStore,
                WorkspaceWorkerStore,
            },
            SandboxEventKind,
        },
    };
    use std::{
        cell::Cell,
        time::{Duration, SystemTime},
    };

    let config = WorkspaceWorkerConfig::new("workspace-owner", "test");
    let typed = TypedFailure {
        class: "fixture_failure".into(),
        detail: "workspace preparation failed".into(),
    };
    for (retryable, custody_deferred, delay) in [
        (true, false, Some(config.retry_delay)),
        (true, true, Some(config.pending_delay())),
        (false, true, None),
    ] {
        let now = SystemTime::now();
        let (mut parent, _) = runtime_authority_fixture();
        parent.revision = 1;
        let workspace = workspace_fixture(&parent);
        let store = InMemorySandboxStore::default();
        store.create_sandbox(parent.clone()).await.unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();
        let claim = store
            .claim_workspace_work(
                &workspace.id,
                &config.holder,
                rfc3339_at(now),
                rfc3339_at(now + Duration::from_secs(60)),
            )
            .await
            .unwrap()
            .unwrap();
        let called = Cell::new(false);
        let refused = settle_workspace_failure(
            &store,
            &config,
            workspace.clone(),
            now,
            FailureSettlement {
                failure: typed.clone(),
                retryable,
                custody_deferred,
            },
            None,
            |_| -> Option<u64> {
                panic!("unclaimed Workspace cannot capture a failure diagnostic")
            },
        )
        .await;
        assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
        assert_eq!(
            store.get_workspace(&claim.id).await.unwrap(),
            Some(claim.clone())
        );

        let diagnostic = settle_workspace_failure(
            &store,
            &config,
            claim.clone(),
            now,
            FailureSettlement {
                failure: typed.clone(),
                retryable,
                custody_deferred,
            },
            None,
            |observed| {
                assert_eq!(observed, &claim);
                called.set(true);
                Some(observed.revision)
            },
        )
        .await
        .unwrap();
        let saved = store.get_workspace(&claim.id).await.unwrap().unwrap();
        let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
        assert_eq!(saved.revision, claim.revision + 1);
        assert!(saved.work.lease.is_none());
        if let Some(delay) = delay {
            assert_eq!(saved.status, WorkspaceStatus::Preparing);
            assert_eq!(saved.work.ready_at, rfc3339_at(now + delay));
            assert_eq!(saved.work.attempts, claim.work.attempts + 1);
            assert!(!called.get());
            assert_eq!(diagnostic, None);
            assert!(events.is_empty());
        } else {
            assert_eq!(saved.status, WorkspaceStatus::Failed);
            assert_eq!(saved.failed.as_ref(), Some(&typed));
            assert!(called.get());
            assert_eq!(diagnostic, Some(claim.revision));
            assert!(matches!(events.as_slice(), [event] if matches!(
                &event.kind, SandboxEventKind::WorkspaceFailed { workspace_id, failure }
                    if workspace_id == &claim.id && failure == &typed
            )));
        }
    }
}
