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
    store.lock().agents.insert(agent.id.clone(), agent);
}

fn replace_worktree_status(store: &InMemorySandboxStore, agent: &Agent, status: WorktreeStatus) {
    store
        .lock()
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

#[tokio::test]
async fn stop_and_delete_cancel_exact_revive_commands_with_their_control_witness() {
    use super::transactions::revive_admission::tests::reserve_message;
    use crate::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use crate::sandbox::lifecycle::MajorOpKind;
    use crate::sandbox::runtime_update_lifecycle_tests::pause;
    use crate::sandbox::runtime_update_test_support::{home, native};
    use crate::sandbox::store::{
        SandboxLifecycleCommand, SandboxLifecycleCommandResult, SandboxLifecycleCommandStore,
    };
    use crate::sandbox::SandboxReviveCause;

    for kind in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let store = ready_store(1).await;
        let agent = created(
            store
                .admit_agent(admission("revive-control"))
                .await
                .unwrap(),
        )
        .agent;
        assert_eq!(agent.status, AgentStatus::Starting);
        let mut parent = native();
        parent.id = agent.sandbox_id.clone();
        parent.lifecycle.home = Some(Box::new(home(&parent.id)));
        pause(&mut parent);
        parent.revision = 1;
        parent.validate().unwrap();
        store
            .lock()
            .sandboxes
            .insert(parent.id.clone(), parent.clone());

        let trigger = reserve_message(&store, &parent, &agent, "explicit-trigger").await;
        let untouched = reserve_message(&store, &parent, &agent, "ordinary-before-revive").await;
        let SandboxLifecycleCommandResult::Accepted(outcome) = store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                parent.id.clone(),
                parent.owner.clone(),
                NOW.into(),
                SandboxReviveCause::ExplicitRequest,
            ))
            .await
            .unwrap()
        else {
            panic!("retained Revive was refused");
        };
        let in_revive = reserve_message(&store, &outcome.sandbox, &agent, "held-in-revive").await;
        store
            .lock()
            .revive_authority
            .get_mut(&parent.id)
            .unwrap()
            .trigger = Some(trigger.clone());
        let trigger_id = &trigger.envelope.command_id;
        let before;
        {
            let mut state = store.lock();
            before = state.clone();
            let mut duplicate =
                state.lifecycle_command_origins[&in_revive.envelope.command_id].clone();
            duplicate.receipt = trigger.clone();
            duplicate.receipt.event_cursor ^= 1;
            state
                .lifecycle_command_origins
                .insert(trigger_id.clone(), duplicate);
        }
        let refused = if kind == MajorOpKind::StopAgent {
            store
                .schedule_agent_stop(stop_request(&agent, AgentStopReason::Owner))
                .await
        } else {
            store.schedule_agent_delete(delete_request(&agent)).await
        };
        assert!(matches!(refused, Err(AgentControlStoreError::Conflict)));
        {
            let mut state = store.lock();
            assert_eq!(state.agents, before.agents);
            assert_eq!(state.agent_commands, before.agent_commands);
            assert!(state.revive_command_interruptions.is_empty());
            state
                .lifecycle_command_origins
                .get_mut(trigger_id)
                .unwrap()
                .receipt = trigger.clone();
        }
        let revive = outcome.sandbox.in_flight_operation().unwrap();
        let scheduled = if kind == MajorOpKind::StopAgent {
            store
                .schedule_agent_stop(stop_request(&agent, AgentStopReason::Owner))
                .await
        } else {
            store.schedule_agent_delete(delete_request(&agent)).await
        }
        .unwrap()
        .into_agent();

        let control = scheduled.operation_lease().unwrap();
        let state = store.lock();
        for receipt in [&trigger, &in_revive] {
            let id = &receipt.envelope.command_id;
            let cancelled = &state.agent_commands[id];
            let witness = &state.revive_command_interruptions[id];
            assert_eq!(cancelled.status, AgentResponseStatus::Cancelled);
            assert_eq!(cancelled.revision, witness.prior_revision + 1);
            assert_eq!(&cancelled.receipt, receipt);
            assert_eq!(&witness.receipt, receipt);
            assert_eq!(witness.sandbox_id, parent.id);
            assert_eq!(witness.revive_operation_id, revive.op_id);
            assert_eq!(witness.revive_originating_fence, revive.originating_fence());
            assert_eq!(witness.control_operation_id, control.op_id);
            assert_eq!(witness.control_kind, kind);
            assert_eq!(witness.control_fence, control.op_fence);
            assert_eq!(witness.cutoff_seq, scheduled.conversation.last_seq);
        }
        let untouched = &untouched.envelope.command_id;
        assert_eq!(
            state.agent_commands[untouched].status,
            AgentResponseStatus::Queued
        );
        assert!(!state.revive_command_interruptions.contains_key(untouched));
        drop(state);
        assert_eq!(
            store
                .get_command(&trigger.envelope.command_id)
                .await
                .unwrap()
                .unwrap()
                .revision,
            2,
        );
    }
}
