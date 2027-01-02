//! Settle a Workspace child after proving the Sandbox is offline.

use super::*;
use cma_operation_runner::fenced_timeout::delete_agent_rules::terminal::{
    delete_worktree_publication, DeleteWorktreePublication,
};
use cma_operation_runner::fenced_timeout::delete_settlement_rules::delete_memory_sequence;
use cma_operation_runner::fenced_timeout::remove_workspace_offline::{
    offline_removal_child_entry, offline_removal_child_pause, offline_removal_delete_lease,
    offline_removal_first_message, offline_removal_history_tail, offline_removal_stop_reason,
    offline_removal_worktree_backlink, OfflineRemovalFirstMessage,
};

pub(super) fn settle_offline_child(
    state: &mut State,
    workspace: &Workspace,
    before: Agent,
    at: &str,
) -> Result<Option<(String, String)>, SandboxStoreError> {
    use crate::sandbox::store::memory::agent_control::stage_workspace_removal_delete;
    use crate::sandbox::store::{AgentControlResult, AgentControlTarget, AgentDeleteRequest};

    let selected = Workspace::removal_agent_action(SandboxStatus::Paused, before.status);
    if !offline_removal_child_entry(before.status, selected) {
        return Err(SandboxStoreError::Conflict);
    }
    let workspace_scope = RemovalChildScope {
        workspace_id: workspace.id.as_str(),
        sandbox_id: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
    };
    let tree = state
        .worktrees
        .get(&before.worktree_id)
        .filter(|tree| {
            removal_child_belongs(
                workspace_scope,
                RemovalChildScope {
                    workspace_id: tree.workspace_id.as_str(),
                    sandbox_id: tree.sandbox_id.as_str(),
                    owner: tree.owner.as_str(),
                },
            ) && offline_removal_worktree_backlink(
                workspace.id.as_str(),
                before.id.as_str(),
                tree.workspace_id.as_str(),
                tree.agent_id.as_ref().map(AgentId::as_str),
            )
        })
        .ok_or(SandboxStoreError::Conflict)?;
    let worktree_removal =
        crate::sandbox::store::memory::agent_lifecycle::startup::offline_worktree_materialization(
            state, &before, workspace, tree,
        )?
        .map(|key| (key, tree.path.clone()));
    let stop_reason = offline_removal_stop_reason(
        before.status,
        before.operation_lease().map(ActiveOpLease::observe),
        before.requested_stop_reason.clone(),
    )
    .map_err(|()| SandboxStoreError::Conflict)?;
    // The parent's proved suspension already quiesced these Agents. Project
    // that status inside the candidate so Delete can use the canonical transition.
    let target = if offline_removal_child_pause(before.status) {
        let mut paused = before.clone();
        paused
            .transition(AgentStatus::Paused, at.to_owned(), None)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let target = AgentControlTarget::from(&paused);
        state.agents.insert(paused.id.clone(), paused);
        target
    } else {
        AgentControlTarget::from(&before)
    };
    let staged = stage_workspace_removal_delete(
        state,
        AgentDeleteRequest {
            target,
            requested_at: at.to_owned(),
        },
    )
    .map_err(child_control_error)?;
    let mut agent = match staged {
        AgentControlResult::Scheduled(agent) | AgentControlResult::Existing(agent) => agent,
    };
    let lease = agent
        .operation_lease()
        .filter(|lease| offline_removal_delete_lease(agent.status, Some(lease.observe())))
        .cloned()
        .ok_or(SandboxStoreError::Conflict)?;
    let closure_events = seal_conversation(&mut agent, at)?;
    append_delete_history(state, &mut agent, closure_events, at)?;
    crate::sandbox::store::memory::agent_commands::settle_workspace_delete_commands(
        state, &agent, &lease, at,
    )?;
    crate::sandbox::store::memory::bindings::retire_workspace_delete_bindings(
        state, &agent, &lease, at,
    )?;
    let tree = state
        .worktrees
        .get_mut(&agent.worktree_id)
        .ok_or(SandboxStoreError::Conflict)?;
    if !offline_removal_worktree_backlink(
        workspace.id.as_str(),
        agent.id.as_str(),
        tree.workspace_id.as_str(),
        tree.agent_id.as_ref().map(AgentId::as_str),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    match delete_worktree_publication(tree.status, tree.revision) {
        DeleteWorktreePublication::AlreadyRemoved => {}
        DeleteWorktreePublication::RevisionExhausted => return Err(SandboxStoreError::Conflict),
        DeleteWorktreePublication::Remove { revision } => {
            tree.status = WorktreeStatus::Removed;
            tree.revision = revision;
            let worktree_id = tree.id.clone();
            append_sandbox_event(
                state,
                &workspace.sandbox_id,
                at.to_owned(),
                SandboxEventKind::WorktreeRemoved {
                    workspace_id: workspace.id.clone(),
                    worktree_id,
                },
            )?;
        }
    }
    if let Some(reason) = stop_reason {
        agent.stop_reason = Some(reason);
        agent.stopped_at = Some(at.to_owned());
    }
    agent.work.cleanup_debt.clear();
    agent.work.settle(at.to_owned());
    agent.hydrate_operation_lease(None);
    agent
        .transition(AgentStatus::Deleted, at.to_owned(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    append_delete_history(state, &mut agent, [AgentLogKind::Deleted], at)?;
    let agent_id = agent.id.clone();
    if let Some(checkpoint) = state
        .agent_message_checkpoints
        .get(&agent_id)
        .and_then(|previous| previous.advance(&before, &agent))
    {
        state
            .agent_message_checkpoints
            .insert(agent_id.clone(), checkpoint);
    }
    record_agent_delete_witness(state, &lease, &agent)?;
    state.agents.insert(agent_id.clone(), agent);
    append_sandbox_event(
        state,
        &workspace.sandbox_id,
        at.to_owned(),
        SandboxEventKind::AgentDeleted { agent_id },
    )?;
    Ok(worktree_removal)
}

fn seal_conversation(agent: &mut Agent, at: &str) -> Result<Vec<AgentLogKind>, SandboxStoreError> {
    use crate::sandbox::store::open_send_rules::awaits_proof;
    use crate::sandbox::FirstMessageFailure;

    let conversation = &mut agent.conversation;
    conversation.turn_timeout = None;
    conversation.queued_messages.clear();
    if conversation
        .operation
        .as_ref()
        .is_some_and(|operation| awaits_proof(operation.state.send_state()))
    {
        conversation.operation = None;
    }
    let mut events = Vec::from_iter(conversation.interrupt_active_turn());
    let observed = conversation.first_message.as_mut().map(|first| {
        let delivery = first.state;
        (first, delivery)
    });
    let (first, result) = match offline_removal_first_message(observed) {
        OfflineRemovalFirstMessage::Preserve => return Ok(events),
        OfflineRemovalFirstMessage::FailBeforeDispatch(first) => {
            let result = first.fail_startup(at.to_owned());
            (first, result)
        }
        OfflineRemovalFirstMessage::FailAttempted(first) => {
            let result = FirstMessageFailure::new(
                "owner_stopped",
                "the Agent stopped before the first message completed",
                false,
                at,
            )
            .and_then(|failure| first.fail(failure));
            (first, result)
        }
    };
    result.map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    events.push(AgentLogKind::FirstMessageChanged {
        state: first.state,
        recovery_generation: first.recovery_generation,
    });
    Ok(events)
}

fn append_delete_history(
    state: &mut State,
    agent: &mut Agent,
    events: impl IntoIterator<Item = AgentLogKind>,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let logs = state.agent_logs.entry(agent.id.clone()).or_default();
    if !offline_removal_history_tail(
        logs.last().map(|entry| entry.seq),
        agent.conversation.last_seq,
    ) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    for kind in events {
        let seq = delete_memory_sequence(agent.conversation.last_seq)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        logs.push(AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: at.to_owned(),
            kind,
        });
        agent.conversation.last_seq = seq;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::{agent, NOW};
    use crate::sandbox::{
        AgentOperationIntent, AgentOperationRecord, FirstMessageDelivery, FirstMessageRecord,
    };

    #[test]
    fn offline_child_closes_the_first_message_before_its_deleted_log() {
        for (attempted, expected_code) in [(false, "agent_startup_failed"), (true, "owner_stopped")]
        {
            let mut child = agent("agt_offline_closure", "offline-closure", 0);
            child.conversation.last_seq = 0;
            let mut first = FirstMessageRecord::new("input", "fixture", NOW).unwrap();
            if attempted {
                first.fence_dispatch(1, 1, NOW.into()).unwrap();
                child.conversation.active_turn = Some(1);
            }
            child.conversation.first_message = Some(first);
            let mut operation =
                AgentOperationRecord::new(1, 1, 1, AgentOperationIntent::Interrupt, NOW.into())
                    .unwrap();
            if !attempted {
                operation.mark_write_confirmed(NOW.into()).unwrap();
            }
            child.conversation.operation = Some(operation.clone());

            let mut state = State::default();
            let closure = seal_conversation(&mut child, NOW).unwrap();
            let first = child.conversation.first_message.as_ref().unwrap();
            assert_eq!(first.failure.as_ref().unwrap().code, expected_code);
            assert_eq!(first.failed_at.as_deref(), Some(NOW));
            assert!(child.conversation.active_turn.is_none());
            assert_eq!(
                child.conversation.operation,
                (!attempted).then_some(operation)
            );
            let expected = if attempted {
                vec![
                    AgentLogKind::TurnInterrupted { turn_sequence: 1 },
                    AgentLogKind::FirstMessageChanged {
                        state: FirstMessageDelivery::Failed,
                        recovery_generation: 0,
                    },
                ]
            } else {
                vec![AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::Failed,
                    recovery_generation: 0,
                }]
            };
            assert_eq!(closure, expected);
            append_delete_history(&mut state, &mut child, closure, NOW).unwrap();
            let last = child.conversation.last_seq;
            child.conversation.last_seq += 1;
            assert_eq!(
                append_delete_history(&mut state, &mut child, [AgentLogKind::Deleted], NOW),
                Err(SandboxStoreError::SequenceConflict)
            );
            assert_eq!(state.agent_logs[&child.id].len() as u64, last);
            child.conversation.last_seq = last;
            append_delete_history(&mut state, &mut child, [AgentLogKind::Deleted], NOW).unwrap();
            let logs = &state.agent_logs[&child.id];
            assert_eq!(logs.last().unwrap().kind, AgentLogKind::Deleted);
            assert_eq!(logs.last().unwrap().seq, last + 1);
            assert!(seal_conversation(&mut child, NOW).unwrap().is_empty());
        }
    }
}
