use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    AgentControlStore, AgentControlTarget, AgentStopRequest, SandboxLifecycleAgentScope,
    SandboxLifecycleExecutionStore, SandboxLifecycleMutation, SandboxMutationGuard,
};

pub(super) async fn guarded_pause(harness: &Harness, now: SystemTime) -> Sandbox {
    let at = rfc3339_at(now);
    let active = harness
        .store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let now_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        active.operation_lease(),
        "fixture-removal-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-agent-worker".into(),
        now_ms,
    )
    .unwrap();
    let mut pausing = active.clone();
    pausing
        .begin_pause(at.clone(), None, lease.clone())
        .unwrap();
    harness
        .store
        .save_sandbox(active.revision, pausing.clone())
        .await
        .unwrap();

    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&lease.owner_member, lease.op_fence, at.clone())
        .unwrap();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&pausing),
        sandbox: paused.clone(),
        agents: Vec::new(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at,
        events: vec![SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Paused,
        }],
    };
    let mut stale = mutation.clone();
    stale.guard.op_lease.as_mut().unwrap().op_fence += 1;
    assert_eq!(
        harness.store.commit_sandbox_lifecycle(stale).await,
        Err(SandboxStoreError::Conflict)
    );
    harness
        .store
        .commit_sandbox_lifecycle(mutation)
        .await
        .unwrap();
    assert_eq!(paused.workspace_offline_pause_fence(), Some(lease.op_fence));
    paused
}

#[tokio::test]
async fn active_workspace_removal_stops_and_deletes_a_paused_agent() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let mut child = settlement_fixture::admit_ready_agent(&harness, "paused-child").await;
    let original_revision = child.revision;
    let at = rfc3339_at(SystemTime::now());
    child
        .transition(AgentStatus::Paused, at.clone(), None)
        .unwrap();
    harness
        .store
        .save_agent(original_revision, child.clone())
        .await
        .unwrap();
    let request = || AgentStopRequest {
        target: AgentControlTarget::from(&child),
        reason: AgentStopReason::Owner,
        requested_at: at.clone(),
    };
    assert!(harness.store.schedule_agent_stop(request()).await.is_err());
    assert_workspace_child_removal(&harness, &child).await;
}

#[tokio::test]
async fn paused_workspace_removal_refuses_a_parent_without_pause_custody() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let child = harness.admit("unproved-offline-removal", Vec::new()).await;
    let store = &harness.store;
    let workspace = store
        .get_workspace(&harness.workspace.id)
        .await
        .unwrap()
        .unwrap();
    let mut parent = store
        .get_sandbox(&workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = parent.revision;
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    parent.revision += 1;
    assert!(parent.operation_lease().is_none());
    store.save_sandbox(revision, parent.clone()).await.unwrap();
    let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let requests = harness.backend.requests().await.len();
    assert_eq!(
        store
            .begin_workspace_removal(
                &workspace.id,
                &workspace.owner,
                rfc3339_at(SystemTime::now())
            )
            .await,
        Err(SandboxStoreError::WorkspaceRemovalSandboxPaused)
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap().as_ref(),
        Some(&workspace)
    );
    assert_eq!(harness.stored(&child.id).await, child);
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
        events
    );
    assert!(store
        .pending_workspace_removal_paths(&parent)
        .unwrap()
        .is_empty());
    assert_eq!(harness.backend.requests().await.len(), requests);
}
