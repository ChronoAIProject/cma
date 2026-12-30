use std::sync::Arc;

use crate::ids::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use crate::sandbox::store::{
    AgentAdmissionStore, AgentControlResult, AgentControlStore, AgentControlStoreError,
    AgentControlTarget, AgentDeleteRequest, AgentLogStore, AgentStopRequest, AgentStore,
    AgentWorkMutation, SandboxEventStore, SandboxStoreError, VersionedWorktree,
};
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, SandboxEventKind, TypedFailure,
    WorktreeStatus,
};

use super::agent_admission_tests::{admission, created, ready_store, NOW};
use super::InMemorySandboxStore;

mod delete;
mod integrity;
mod retirement_stop_tests;
mod stop;

const MINUTE: &str = "2026-09-05T00:01:00Z";

#[tokio::test]
async fn retained_work_fence_survives_stop_and_delete_admission() {
    for delete in [false, true] {
        let store = ready_store(1).await;
        let creation = created(store.admit_agent(admission("retained-work")).await.unwrap());
        let status = if delete {
            AgentStatus::Stopped
        } else {
            AgentStatus::Ready
        };
        let mut original = terminal_agent(creation.agent, status);
        original.work.next_fence = 17;
        replace_agent(&store, original.clone());
        let result = if delete {
            store.schedule_agent_delete(delete_request(&original)).await
        } else {
            store
                .schedule_agent_stop(stop_request(&original, AgentStopReason::Owner))
                .await
        };
        let scheduled = result.unwrap().into_agent();
        assert_eq!(scheduled.operation_lease().unwrap().op_fence, 17);
        assert_eq!(scheduled.work.next_fence, 18);
        assert_eq!(
            store.get_agent(&original.id).await.unwrap(),
            Some(scheduled)
        );
    }
}

fn stop_request(agent: &Agent, reason: AgentStopReason) -> AgentStopRequest {
    AgentStopRequest {
        target: AgentControlTarget::from(agent),
        reason,
        requested_at: MINUTE.into(),
    }
}

fn delete_request(agent: &Agent) -> AgentDeleteRequest {
    AgentDeleteRequest {
        target: AgentControlTarget::from(agent),
        requested_at: MINUTE.into(),
    }
}

fn replace_agent(store: &InMemorySandboxStore, agent: Agent) {
    store.lock().domain.agents.insert(agent.id.clone(), agent);
}

fn replace_worktree_status(store: &InMemorySandboxStore, agent: &Agent, status: WorktreeStatus) {
    store
        .lock()
        .domain
        .worktrees
        .get_mut(&agent.worktree_id)
        .unwrap()
        .status = status;
}

fn terminal_agent(mut agent: Agent, status: AgentStatus) -> Agent {
    agent.status = status;
    agent.work.settle(NOW.into());
    agent.hydrate_operation_lease(None);
    agent.requested_stop_reason = None;
    agent.stop_reason = None;
    agent.stopped_at = None;
    agent.deleted_at = None;
    agent.failure = None;
    match status {
        AgentStatus::Stopped => {
            agent.conversation.conversation_id = Some("conversation-control".into());
            agent.conversation.runtime_generation = Some(1);
            agent.stopped_at = Some(NOW.into());
            agent.stop_reason = Some(AgentStopReason::Owner);
        }
        AgentStatus::Failed => {
            agent.failure = Some(TypedFailure {
                class: "startup_failed".into(),
                detail: "startup failed".into(),
            });
        }
        AgentStatus::Deleted => {
            agent.conversation.conversation_id = Some("conversation-control".into());
            agent.conversation.runtime_generation = Some(1);
            agent.stopped_at = Some(NOW.into());
            agent.stop_reason = Some(AgentStopReason::Owner);
            agent.deleted_at = Some(NOW.into());
        }
        _ => {}
    }
    agent
}

fn claim_control(store: &InMemorySandboxStore, mut agent: Agent, worker: &str) -> (Agent, String) {
    use std::time::{Duration, UNIX_EPOCH};

    let admitted = agent.operation_lease().unwrap();
    let acquired_at = admitted.lease_until_ms;
    let lease = admitted.take_over(worker.into(), acquired_at).unwrap();
    let appended_at =
        crate::rfc3339_at(UNIX_EPOCH + Duration::from_millis(u64::try_from(acquired_at).unwrap()));
    agent.hydrate_operation_lease(Some(lease));
    replace_agent(store, agent.clone());
    (agent, appended_at)
}
