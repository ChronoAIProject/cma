use super::*;
use crate::sandbox::agent_work::OriginalOpenReceipt;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::checkpoint;
use crate::sandbox::store::{
    SandboxEventStore, WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceAdmissionResult,
    WorkspaceAdmissionStore,
};
use crate::sandbox::{AgentCleanupDebt, SandboxEventKind};

fn pause(store: &InMemorySandboxStore) -> Sandbox {
    let mut state = store.lock();
    let parent = state.domain.sandboxes.get_mut(&sandbox(4).id).unwrap();
    let mut suspended = crate::sandbox::lifecycle_test_support::sandbox()
        .runtime
        .unwrap();
    suspended.provision_generation = Some(1);
    suspended.boot_id = Some("a".repeat(32));
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    parent.work = SandboxWorkState::settled(NOW.into());
    parent.lifecycle.home = Some(Box::new(
        crate::sandbox::lifecycle_test_support::retained_launch_home(&parent.id),
    ));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.suspended_runtime = Some(Box::new(suspended));
    parent.lifecycle.home_recovery = parent.lifecycle.select_home_recovery().unwrap();
    parent.lifecycle.checkpoints.latest = Some(checkpoint(1, NOW));
    parent.validate().unwrap();
    parent.clone()
}

fn workspace_request(name: &str) -> WorkspaceAdmission {
    let mut value = workspace();
    value.id = WorkspaceId::generate();
    value.name = name.into();
    value.path = format!("/home/cma/{name}");
    value.status = WorkspaceStatus::Preparing;
    value.work = WorkspaceWorkState::new(NOW.into());
    value.resolved_commit = None;
    value.ready_at = None;
    WorkspaceAdmission {
        binding: None,
        workspace: value,
        kind: WorkspaceAdmissionKind::Manual,
        event_at: NOW.into(),
    }
}

#[tokio::test]
async fn paused_agent_admission_revives_once_and_replay_keeps_the_reservation() {
    let store = ready_store(4).await;
    let parent = pause(&store);
    let request = admission("paused-create");
    let (left, right) = tokio::join!(
        store.admit_agent(request.clone()),
        store.admit_agent(request.clone())
    );
    let results = [left.unwrap(), right.unwrap()];
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, AgentAdmissionResult::Created(_)))
            .count(),
        1
    );
    assert_eq!(results[0].creation(), results[1].creation());
    let reviving = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    let lease = reviving.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(
        lease.op_fence,
        parent
            .operation_lease()
            .map_or(1, |previous| previous.op_fence + 1)
    );
    assert!(!reviving.restores_agent(&results[0].creation().agent));
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap().len(),
        3
    );

    let mut claimed = reviving.clone();
    let claimed_lease = lease
        .take_over("restore-worker".into(), lease.lease_until_ms)
        .unwrap();
    claimed.hydrate_operation_lease(Some(claimed_lease));
    store
        .lock()
        .domain
        .sandboxes
        .insert(parent.id.clone(), claimed.clone());
    store
        .admit_agent(admission("during-revival"))
        .await
        .unwrap();
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(claimed));
}

#[tokio::test]
async fn paused_agent_rejections_do_not_schedule_revival_or_allocate_worktrees() {
    let store = ready_store(1).await;
    store.admit_agent(admission("existing")).await.unwrap();
    let paused = pause(&store);
    assert!(matches!(
        store.admit_agent(admission("over-limit")).await,
        Err(SandboxStoreError::AgentLimitReached { .. })
    ));
    let mut foreign = admission("foreign");
    foreign.owner = SubjectId::new("other-owner");
    assert_eq!(
        store.admit_agent(foreign).await.unwrap_err(),
        SandboxStoreError::WorkspaceNotReady
    );
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(paused));
    assert_eq!(store.lock().domain.worktrees.len(), 1);
}

#[tokio::test]
async fn paused_workspace_admission_is_atomic_and_conflicts_leave_it_paused() {
    let store = ready_store(4).await;
    let paused = pause(&store);
    assert_eq!(
        store
            .admit_workspace(workspace_request("project"))
            .await
            .unwrap_err(),
        SandboxStoreError::WorkspaceNameConflict
    );
    assert!(matches!(
        store.admit_workspace(workspace_request("second")).await,
        Err(SandboxStoreError::WorkspaceLimitReached { .. })
    ));
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap(),
        Some(paused.clone())
    );
    store.lock().domain.workspaces.clear();
    let request = workspace_request("new-project");
    let admitted = store.admit_workspace(request).await.unwrap();
    assert!(matches!(admitted, WorkspaceAdmissionResult::Created(_)));
    let reviving = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    let lease = reviving.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_fence, 1);
    let events = store.sandbox_events(&paused.id, 0, 20).await.unwrap();
    assert_eq!(events.len(), 2);
    assert!(matches!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving
        }
    ));
}

#[tokio::test]
async fn restore_exclusion_requires_no_checkpoint_membership_or_runtime_effect_history() {
    let store = ready_store(4).await;
    let paused = pause(&store);
    let creation = created(store.admit_agent(admission("unstarted")).await.unwrap());
    let reviving = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert!(!reviving.restores_agent(&creation.agent));
    let mut changed = creation.agent.clone();
    changed.work.cleanup_debt.push(AgentCleanupDebt::open(
        format!("agent:{}:open:v1", changed.id),
        "a".repeat(64),
    ));
    assert!(!reviving.restores_agent(&changed));
    changed.work.cleanup_debt.clear();
    changed.work.original_open = Some(OriginalOpenReceipt::new(
        format!("agent:{}:open:v1", changed.id),
        "a".repeat(64),
        NOW.into(),
    ));
    assert!(!reviving.restores_agent(&changed));

    let mut published = creation.agent;
    published.status = AgentStatus::Paused;
    published.ready_at = Some(NOW.into());
    assert!(reviving.restores_agent(&published));
    let mut stopping = published.clone();
    stopping
        .request_stop(crate::sandbox::AgentStopReason::Owner, NOW.into())
        .unwrap();
    assert!(!reviving.restores_agent(&stopping));
    let mut without_home = reviving.clone();
    without_home.lifecycle.home_recovery = None;
    assert!(!without_home.restores_agent(&published));
}
