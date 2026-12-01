use super::*;
use layer2_core::sandbox::ProvisioningExecution;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn execution_pins_survive_reopen_and_reject_cas_or_transaction_replacement() {
    let (client, name) = database("execution_pins").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_execution");
    store.create_sandbox(parent.clone()).await.unwrap();
    let child = ready_workspace(&parent, "wks_execution", "execution");
    store.create_workspace(child.clone()).await.unwrap();
    let policy = ProvisioningExecution {
        command_timeout_seconds: 20,
        total_timeout_seconds: 30,
        clone_depth: 2,
    };
    let mut pinned = parent.clone();
    pinned.work.execution = Some(policy);
    pinned.revision += 1;
    store
        .save_sandbox(parent.revision, pinned.clone())
        .await
        .unwrap();
    let mut pinned_child = child.clone();
    pinned_child.work.execution = Some(policy);
    pinned_child.revision += 1;
    store
        .save_workspace(child.revision, pinned_child.clone())
        .await
        .unwrap();
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened.get_sandbox(&parent.id).await.unwrap(),
        Some(pinned.clone())
    );
    assert_eq!(
        reopened.get_workspace(&child.id).await.unwrap(),
        Some(pinned_child.clone())
    );
    let before_events = reopened.sandbox_events(&parent.id, 0, 10).await.unwrap();
    let failure = TypedFailure {
        class: "fixture_terminal_failure".into(),
        detail: "fixture execution failed".into(),
    };
    let mut failed = pinned.clone();
    failed
        .transition(SandboxStatus::Failed, MINUTE.into(), Some(failure.clone()))
        .unwrap();
    let pinned_revision = pinned.revision;
    let publish_failure = |sandbox| SandboxTransaction::SaveSandboxAndAppend {
        command_revival: None,
        released_runtime: None,
        expected_revision: pinned_revision,
        sandbox: Box::new(sandbox),
        event_at: MINUTE.into(),
        event: SandboxEventKind::Failed {
            failure: failure.clone(),
        },
    };
    for replacement in [None, Some(ProvisioningExecution::default())] {
        let mut next = pinned.clone();
        next.work.execution = replacement;
        next.revision += 1;
        assert_eq!(
            reopened.save_sandbox(pinned.revision, next.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        let mut next = failed.clone();
        next.work.execution = replacement;
        assert_eq!(
            reopened
                .commit(SandboxTransaction::SaveSandboxAndAppend {
                    command_revival: None,
                    released_runtime: None,
                    expected_revision: pinned.revision,
                    sandbox: Box::new(next),
                    event_at: NOW.into(),
                    event: SandboxEventKind::CredentialChanged { key_generation: 1 }
                })
                .await,
            Err(SandboxStoreError::Conflict)
        );
        let mut next = pinned_child.clone();
        next.work.execution = replacement;
        next.revision += 1;
        assert_eq!(
            reopened
                .save_workspace(pinned_child.revision, next.clone())
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            reopened
                .commit(SandboxTransaction::SaveWorkspaceAndAppend {
                    repository_runtime: None,
                    expected_revision: pinned_child.revision,
                    workspace: Box::new(next),
                    event_at: NOW.into(),
                    event: SandboxEventKind::WorkspaceReady {
                        workspace_id: child.id.clone(),
                        resolved_commit: pinned_child.resolved_commit.clone().unwrap()
                    }
                })
                .await,
            Err(SandboxStoreError::Conflict)
        );
    }
    assert_eq!(
        reopened.get_sandbox(&parent.id).await.unwrap(),
        Some(pinned)
    );
    assert_eq!(
        reopened.get_workspace(&child.id).await.unwrap(),
        Some(pinned_child)
    );
    assert_eq!(
        reopened.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        before_events
    );
    reopened
        .commit(publish_failure(failed.clone()))
        .await
        .unwrap();
    assert_eq!(
        reopened.get_sandbox(&parent.id).await.unwrap(),
        Some(failed)
    );
    let events = reopened.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), before_events.len() + 1);
    assert_eq!(
        events.last().unwrap().kind,
        SandboxEventKind::Failed { failure }
    );
    client.database(&name).drop().await.unwrap();
}
