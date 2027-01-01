use std::sync::Arc;

#[path = "answer_deliverables_tests.rs"]
mod answer_deliverables;
#[path = "lifecycle_transition_contract_tests.rs"]
mod transition_contract;

use super::lifecycle::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};
use super::store::{
    AgentLogStore, AgentStore, SandboxEventStore, SandboxStore, SandboxTransaction,
    SandboxTransactionStore, WorkspaceStore, WorktreeStore,
};
use super::*;
use crate::ids::{
    AgentId, AgentProfileId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId,
    WorkspaceProfileId, WorktreeId,
};
use crate::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileSnapshot,
};

const NOW: &str = "2026-09-05T00:00:00Z";

pub(super) use super::environment_test_support::{agent, sandbox, workspace, worktree};

#[test]
fn legacy_agent_without_grants_deserializes_fail_closed() {
    let mut value = serde_json::to_value(agent()).unwrap();
    value.as_object_mut().unwrap().remove("capabilities");
    let restored: Agent = serde_json::from_value(value).unwrap();
    assert_eq!(restored.capabilities, crate::RuntimeCapabilities::default());
}

#[test]
fn every_status_pair_is_governed_by_an_explicit_whitelist() {
    let sandbox_statuses = [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ];
    let expected = [
        (SandboxStatus::Provisioning, SandboxStatus::Active),
        (SandboxStatus::Provisioning, SandboxStatus::Reviving),
        (SandboxStatus::Active, SandboxStatus::Pausing),
        (SandboxStatus::Active, SandboxStatus::Reviving),
        (SandboxStatus::Active, SandboxStatus::Rotating),
        (SandboxStatus::Pausing, SandboxStatus::Paused),
        (SandboxStatus::Pausing, SandboxStatus::Reviving),
        (SandboxStatus::Pausing, SandboxStatus::Active),
        (SandboxStatus::Paused, SandboxStatus::Reviving),
        (SandboxStatus::Reviving, SandboxStatus::Active),
        (SandboxStatus::Reviving, SandboxStatus::Pausing),
        (SandboxStatus::Reviving, SandboxStatus::Paused),
        (SandboxStatus::Rotating, SandboxStatus::Active),
        (SandboxStatus::Rotating, SandboxStatus::Pausing),
        (SandboxStatus::Rotating, SandboxStatus::Paused),
        (SandboxStatus::Retiring, SandboxStatus::Retired),
    ];
    for from in sandbox_statuses {
        for to in sandbox_statuses {
            let expected_allowed = expected.contains(&(from, to))
                || (!matches!(from, SandboxStatus::Failed | SandboxStatus::Retired)
                    && to == SandboxStatus::Failed)
                || (!matches!(from, SandboxStatus::Retiring | SandboxStatus::Retired)
                    && to == SandboxStatus::Retiring);
            assert_eq!(
                from.transition(to).is_ok(),
                expected_allowed,
                "{from:?} -> {to:?}"
            );
        }
    }

    let workspace_statuses = [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Ready,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Removed,
    ];
    let workspace_expected = [
        (WorkspaceStatus::Preparing, WorkspaceStatus::Ready),
        (WorkspaceStatus::Preparing, WorkspaceStatus::Failed),
        (WorkspaceStatus::Preparing, WorkspaceStatus::Removing),
        (WorkspaceStatus::Ready, WorkspaceStatus::Removing),
        (WorkspaceStatus::Failed, WorkspaceStatus::Removing),
        (WorkspaceStatus::Removing, WorkspaceStatus::Removed),
        (WorkspaceStatus::Removing, WorkspaceStatus::Failed),
    ];
    for from in workspace_statuses {
        for to in workspace_statuses {
            assert_eq!(
                from.transition(to).is_ok(),
                workspace_expected.contains(&(from, to)),
                "{from:?} -> {to:?}"
            );
        }
    }

    let worktree_statuses = [
        WorktreeStatus::Creating,
        WorktreeStatus::Ready,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
        WorktreeStatus::Removed,
    ];
    let worktree_expected = [
        (WorktreeStatus::Creating, WorktreeStatus::Ready),
        (WorktreeStatus::Creating, WorktreeStatus::Failed),
        (WorktreeStatus::Ready, WorktreeStatus::Removing),
        (WorktreeStatus::Failed, WorktreeStatus::Removing),
        (WorktreeStatus::Removing, WorktreeStatus::Removed),
    ];
    for from in worktree_statuses {
        for to in worktree_statuses {
            assert_eq!(
                from.transition(to).is_ok(),
                worktree_expected.contains(&(from, to)),
                "{from:?} -> {to:?}"
            );
        }
    }

    let agent_statuses = [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Deleted,
        AgentStatus::Failed,
    ];
    let agent_expected = [
        (AgentStatus::Starting, AgentStatus::Ready),
        (AgentStatus::Starting, AgentStatus::Failed),
        (AgentStatus::Starting, AgentStatus::Deleting),
        (AgentStatus::Ready, AgentStatus::Working),
        (AgentStatus::Ready, AgentStatus::Paused),
        (AgentStatus::Working, AgentStatus::Ready),
        (AgentStatus::Working, AgentStatus::WaitingApproval),
        (AgentStatus::Working, AgentStatus::Paused),
        (AgentStatus::WaitingApproval, AgentStatus::Working),
        (AgentStatus::WaitingApproval, AgentStatus::Ready),
        (AgentStatus::WaitingApproval, AgentStatus::Paused),
        (AgentStatus::Paused, AgentStatus::Ready),
        (AgentStatus::Paused, AgentStatus::Deleting),
        (AgentStatus::Stopping, AgentStatus::Stopped),
        (AgentStatus::Stopping, AgentStatus::Deleting),
        (AgentStatus::Stopped, AgentStatus::Restarting),
        (AgentStatus::Stopped, AgentStatus::Deleting),
        (AgentStatus::Stopped, AgentStatus::Deleted),
        (AgentStatus::Restarting, AgentStatus::Ready),
        (AgentStatus::Restarting, AgentStatus::Stopped),
        (AgentStatus::Restarting, AgentStatus::Deleting),
        (AgentStatus::Failed, AgentStatus::Deleting),
        (AgentStatus::Failed, AgentStatus::Deleted),
        (AgentStatus::Deleting, AgentStatus::Deleted),
    ];
    for from in agent_statuses {
        for to in agent_statuses {
            let is_live = matches!(
                from,
                AgentStatus::Starting
                    | AgentStatus::Ready
                    | AgentStatus::Working
                    | AgentStatus::WaitingApproval
                    | AgentStatus::Paused
            );
            let expected_allowed = agent_expected.contains(&(from, to))
                || (is_live && matches!(to, AgentStatus::Stopping | AgentStatus::Stopped));
            assert_eq!(
                from.transition(to).is_ok(),
                expected_allowed,
                "{from:?} -> {to:?}"
            );
        }
    }
}

#[test]
fn lower_level_prerequisites_require_matching_ready_lineage() {
    let sandbox = sandbox();
    let workspace = workspace();
    let worktree = worktree();
    let agent = agent();
    workspace.validate_prerequisites(&sandbox).unwrap();
    worktree.validate_prerequisites(&workspace).unwrap();
    agent.validate_prerequisites(&worktree).unwrap();

    let mut paused = sandbox;
    paused.status = SandboxStatus::Paused;
    assert!(workspace.validate_prerequisites(&paused).is_err());
}

#[test]
fn revision_overflow_leaves_aggregates_unchanged() {
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.revision = u64::MAX;
    let original = sandbox.clone();
    assert!(sandbox
        .transition(SandboxStatus::Active, "later".into(), None)
        .is_err());
    assert_eq!(sandbox, original);

    let mut workspace = workspace();
    workspace.status = WorkspaceStatus::Preparing;
    workspace.ready_at = None;
    workspace.revision = u64::MAX;
    let original = workspace.clone();
    assert!(workspace
        .transition(WorkspaceStatus::Ready, "later".into(), None)
        .is_err());
    assert_eq!(workspace, original);

    let mut worktree = worktree();
    worktree.status = WorktreeStatus::Creating;
    worktree.revision = u64::MAX;
    let original = worktree.clone();
    assert!(worktree.transition(WorktreeStatus::Ready).is_err());
    assert_eq!(worktree, original);

    let mut agent = agent();
    agent.revision = u64::MAX;
    let original = agent.clone();
    assert!(agent
        .transition(AgentStatus::Ready, "later".into(), None)
        .is_err());
    assert_eq!(agent, original);
}

#[test]
fn agent_control_model_schedules_stop_intent_before_terminal_publication() {
    let mut agent = agent();
    let stop_at = "2026-09-05T00:00:30Z";
    assert_eq!(
        admit(
            AdmissionState::new(SandboxStatus::Active),
            AdmissionRequest::StopAgent(agent.status),
        ),
        AdmissionDecision::Preempt,
    );
    agent
        .request_stop(AgentStopReason::Owner, stop_at.into())
        .unwrap();
    assert_eq!(agent.status, AgentStatus::Stopping);
    assert_eq!(agent.updated_at, stop_at);
    assert_eq!(agent.requested_stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(agent.stop_reason, None);
    assert_eq!(agent.stopped_at, None);

    let scheduled = agent.clone();
    assert!(agent
        .transition(
            AgentStatus::Stopped,
            "2026-09-05T00:01:00Z".into(),
            Some(AgentStopReason::Operator),
        )
        .is_err());
    assert_eq!(agent, scheduled);
    agent
        .transition(
            AgentStatus::Stopped,
            "2026-09-05T00:01:00Z".into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    assert_eq!(agent.requested_stop_reason, None);
    assert_eq!(agent.stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(agent.stopped_at.as_deref(), Some("2026-09-05T00:01:00Z"));
}

#[test]
fn agent_control_model_schedules_delete_without_publishing_deleted() {
    let mut stopped = agent();
    stopped.status = AgentStatus::Stopped;
    stopped.stopped_at = Some(NOW.into());
    stopped.stop_reason = Some(AgentStopReason::Owner);
    stopped.work.settle(NOW.into());
    let original_revision = stopped.revision;
    stopped
        .request_delete("2026-09-05T00:01:00Z".into())
        .unwrap();
    assert_eq!(stopped.status, AgentStatus::Deleting);
    assert_eq!(stopped.deleted_at, None);
    assert_eq!(stopped.revision, original_revision + 1);

    assert_eq!(
        admit(
            AdmissionState::new(SandboxStatus::Active),
            AdmissionRequest::DeleteAgent(AgentStatus::Ready),
        ),
        AdmissionDecision::Conflict409,
    );
}

#[test]
fn agent_control_model_revision_overflow_is_atomic() {
    let mut stopping = agent();
    stopping.revision = u64::MAX;
    let original = stopping.clone();
    assert!(stopping
        .request_stop(AgentStopReason::Owner, NOW.into())
        .is_err());
    assert_eq!(stopping, original);

    let mut deleting = agent();
    deleting.status = AgentStatus::Failed;
    deleting.revision = u64::MAX;
    let original = deleting.clone();
    assert!(deleting.request_delete(NOW.into()).is_err());
    assert_eq!(deleting, original);
}

#[test]
fn every_aggregate_round_trips_and_refuses_unknown_fields() {
    fn round_trip<T>(value: &T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_value(value).unwrap();
        assert_eq!(serde_json::from_value::<T>(json.clone()).unwrap(), *value);
        let mut object = json.as_object().unwrap().clone();
        object.insert("unknown".into(), serde_json::json!(true));
        assert!(serde_json::from_value::<T>(object.into()).is_err());
    }
    round_trip(&sandbox());
    round_trip(&workspace());
    round_trip(&worktree());
    round_trip(&agent());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_logs_remain_gap_free_per_aggregate() {
    let store = Arc::new(InMemorySandboxStore::default());
    store.create_sandbox(sandbox()).await.unwrap();
    store.create_agent(agent()).await.unwrap();
    let mut tasks = Vec::new();
    for index in 0..100 {
        let store = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            store
                .append_sandbox_event(
                    &SandboxId("sbx_test".into()),
                    NOW.into(),
                    SandboxEventKind::CredentialChanged {
                        key_generation: index,
                    },
                )
                .await
                .unwrap();
            store
                .append_agent_log(
                    &AgentId("agt_test".into()),
                    NOW.into(),
                    AgentLogKind::OwnerMessage {
                        content: index.to_string(),
                    },
                )
                .await
                .unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    let sandbox_events = store
        .sandbox_events(&SandboxId("sbx_test".into()), 0, 200)
        .await
        .unwrap();
    let agent_events = store
        .agent_log(&AgentId("agt_test".into()), 0, 200)
        .await
        .unwrap();
    assert_eq!(
        sandbox_events
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        (1..=100).collect::<Vec<_>>()
    );
    assert_eq!(
        agent_events
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        (1..=100).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn worktree_and_agent_transaction_is_atomic() {
    let store = InMemorySandboxStore::default();
    store.create_sandbox(sandbox()).await.unwrap();
    store.create_workspace(workspace()).await.unwrap();
    let worktree = worktree();
    let agent = agent();
    store
        .commit(SandboxTransaction::CreateWorktreeAndAgent {
            worktree: Box::new(worktree.clone()),
            agent: Box::new(agent.clone()),
            event_at: NOW.into(),
            event: SandboxEventKind::AgentCreated {
                workspace_id: workspace().id,
                worktree_id: worktree.id.clone(),
                agent_id: agent.id.clone(),
            },
        })
        .await
        .unwrap();
    assert_eq!(
        store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn duplicate_resource_ids_do_not_replace_existing_records() {
    let store = InMemorySandboxStore::default();
    let original = sandbox();
    store.create_sandbox(original.clone()).await.unwrap();

    let mut duplicate = original.clone();
    duplicate.owner = SubjectId("another-owner".into());
    duplicate.name = "replacement".into();
    assert_eq!(
        store.create_sandbox(duplicate).await.unwrap_err(),
        SandboxStoreError::Duplicate
    );
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(original)
    );
}

#[test]
fn workspace_limits_count_only_live_children_of_the_sandbox() {
    let mut sandbox = sandbox();
    sandbox.limits.max_workspaces = 1;
    let live = workspace();
    assert_eq!(
        enforce_workspace_limit(&sandbox, std::slice::from_ref(&live)),
        Err(SandboxLimitError::WorkspaceLimitReached { limit: 1, live: 1 })
    );

    let mut removed = live.clone();
    removed.status = WorkspaceStatus::Removed;
    removed.removed_at = Some(NOW.into());
    let mut foreign = live;
    foreign.id = WorkspaceId("wks_foreign".into());
    foreign.sandbox_id = SandboxId("sbx_foreign".into());
    assert_eq!(
        enforce_workspace_limit(&sandbox, &[removed, foreign]),
        Ok(())
    );
}

#[test]
fn agent_limits_count_only_live_agents_in_the_selected_workspace() {
    let mut sandbox = sandbox();
    sandbox.limits.max_agents_per_workspace = 2;
    let first = agent();
    let mut second = first.clone();
    second.id = AgentId("agt_second".into());
    second.status = AgentStatus::WaitingApproval;
    assert_eq!(
        enforce_agent_limit(&sandbox, &first.workspace_id, &[first.clone(), second]),
        Err(SandboxLimitError::AgentLimitReached { limit: 2, live: 2 })
    );

    let mut stopped = first.clone();
    stopped.status = AgentStatus::Stopped;
    stopped.stopped_at = Some(NOW.into());
    let mut deleted = first.clone();
    deleted.id = AgentId("agt_deleted".into());
    deleted.status = AgentStatus::Deleted;
    deleted.deleted_at = Some(NOW.into());
    let mut other_workspace = first;
    other_workspace.id = AgentId("agt_other".into());
    other_workspace.workspace_id = WorkspaceId("wks_other".into());
    assert_eq!(
        enforce_agent_limit(
            &sandbox,
            &WorkspaceId("wks_test".into()),
            &[stopped, deleted, other_workspace],
        ),
        Ok(())
    );
}

#[path = "agent_attachments_tests.rs"]
mod attachments;

#[path = "agent_filesystem_tests.rs"]
mod filesystem;

#[path = "desktop_tests.rs"]
mod desktop;
