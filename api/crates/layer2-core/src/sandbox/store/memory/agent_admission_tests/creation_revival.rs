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
    let parent = state.sandboxes.get_mut(&sandbox(4).id).unwrap();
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
async fn native_creation_revives_the_exact_pause_and_transfers_its_message() {
    use crate::sandbox::store::memory::transactions::revive_admission::tests::reserve_message;
    use crate::sandbox::store::{
        SandboxLifecycleAgentScope, SandboxLifecycleCommand, SandboxLifecycleCommandResult,
        SandboxLifecycleCommandStore, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
        SandboxMutationGuard,
    };
    use crate::sandbox::SandboxRuntimeProvisionReservation;
    use cma_operation_runner::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};

    #[derive(Debug)]
    enum Creation {
        NewAgent,
        ReusedTrigger,
        Workspace,
    }
    for creation in [
        Creation::NewAgent,
        Creation::ReusedTrigger,
        Creation::Workspace,
    ] {
        let store = InMemorySandboxStore::default();
        let mut parent = crate::sandbox::runtime_update_test_support::native();
        let mut existing = workspace();
        parent.id = existing.sandbox_id.clone();
        parent.lifecycle.home = Some(Box::new(crate::sandbox::runtime_update_test_support::home(
            &parent.id,
        )));
        parent.revision = 1;
        store.create_sandbox(parent.clone()).await.unwrap();
        existing.owner = parent.owner.clone();
        store.create_workspace(existing.clone()).await.unwrap();

        let mut agent = created(store.admit_agent(admission("original")).await.unwrap()).agent;
        // This fixture needs a pre-existing paused conversation with no startup work.
        {
            let mut state = store.lock();
            agent.status = AgentStatus::Paused;
            agent.work.settle(NOW.into());
            state.agents.insert(agent.id.clone(), agent.clone());
        }
        let started_at = crate::now_rfc3339();
        let SandboxLifecycleCommandResult::Accepted(outcome) = store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                parent.id.clone(),
                parent.owner.clone(),
                started_at.clone(),
                None,
            ))
            .await
            .unwrap()
        else {
            panic!("native Pause was refused");
        };
        let mut paused = outcome.sandbox;
        let pause = paused.in_flight_operation().unwrap().clone();
        let queued = reserve_message(&store, &paused, &agent, "during-native-pause").await;
        let guard = SandboxMutationGuard::capture(&paused);
        paused
            .complete_lifecycle_runtime_suspension(
                &pause.owner_member,
                pause.op_fence,
                started_at.clone(),
            )
            .unwrap();
        store
            .commit_sandbox_lifecycle(SandboxLifecycleMutation {
                guard,
                sandbox: paused.clone(),
                agents: vec![],
                agent_scope: SandboxLifecycleAgentScope::Touched,
                appended_at: started_at.clone(),
                events: vec![SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Pausing,
                    to: SandboxStatus::Paused,
                }],
            })
            .await
            .unwrap();

        match creation {
            Creation::NewAgent => {
                let mut request = admission("new-agent");
                request.event_at = started_at.clone();
                assert!(matches!(
                    store.admit_agent(request).await.unwrap(),
                    AgentAdmissionResult::Created(_)
                ));
            }
            Creation::ReusedTrigger => {
                let mut request = admission("reused-trigger");
                request.event_at = started_at.clone();
                request.origin = AgentOrigin::Trigger {
                    trigger_id: "trg-reuse".into(),
                    launch_id: "lch-reuse".into(),
                };
                let result = store.admit_agent_reusing_profile(request).await.unwrap();
                assert!(matches!(result, AgentAdmissionResult::Existing(_)));
                assert_eq!(result.creation().agent.id, agent.id);
            }
            Creation::Workspace => {
                let mut request = workspace_request("native-creation");
                request.event_at = started_at.clone();
                assert!(matches!(
                    store.admit_workspace(request).await.unwrap(),
                    WorkspaceAdmissionResult::Created(_)
                ));
            }
        }

        let reviving = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let context = store.numbered_revive_context(&parent.id).unwrap();
        assert_eq!(reviving.status, SandboxStatus::Reviving, "{creation:?}");
        assert_eq!(context.runtime_generation, 2, "{creation:?}");
        assert_eq!(context.lease.op_fence, pause.op_fence + 1, "{creation:?}");
        assert_eq!(reviving.in_flight_operation(), Some(&context.lease));
        assert_eq!(
            context.quiescence_target,
            QuiescenceTarget::Allocation {
                allocation_id: parent.id.to_string(),
                claim: Some(ProviderObjectVersion {
                    uid: "claim-uid".into(),
                    resource_version: "1".into(),
                }),
                controller: None,
            }
        );
        assert_eq!(
            reviving.lifecycle.runtime_provision,
            Some(SandboxRuntimeProvisionReservation {
                operation_id: context.lease.op_id.clone(),
                generation: 2,
            })
        );
        let state = store.lock();
        let origin = &state.lifecycle_command_origins[&queued.envelope.command_id];
        assert_eq!(origin.receipt, queued);
        assert!(origin.matches(&parent.id, &context.lease), "{creation:?}");
        assert!(!origin.matches(&parent.id, &pause), "{creation:?}");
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
    assert_eq!(store.lock().worktrees.len(), 1);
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
    store.lock().workspaces.clear();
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
