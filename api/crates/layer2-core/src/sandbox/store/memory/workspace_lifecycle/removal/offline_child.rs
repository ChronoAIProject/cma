//! Settle a Workspace child after proving the Sandbox is offline.

use super::*;

pub(super) fn settle_offline_child(
    state: &mut State,
    workspace: &Workspace,
    before: Agent,
    at: &str,
) -> Result<Option<(String, String)>, SandboxStoreError> {
    use crate::sandbox::store::memory::agent_control::stage_workspace_removal_delete;
    use crate::sandbox::store::{AgentControlResult, AgentControlTarget, AgentDeleteRequest};

    if before.status != AgentStatus::Deleting
        && Workspace::removal_agent_action(SandboxStatus::Paused, before.status)
            != Some(MajorOpKind::DeleteAgent)
    {
        return Err(SandboxStoreError::Conflict);
    }
    let tree = state
        .worktrees
        .get(&before.worktree_id)
        .filter(|tree| {
            tree.workspace_id == workspace.id
                && tree.sandbox_id == workspace.sandbox_id
                && tree.owner == workspace.owner
                && tree.agent_id.as_ref() == Some(&before.id)
        })
        .ok_or(SandboxStoreError::Conflict)?;
    if tree.status == WorktreeStatus::Removed {
        // A removed checkout leaves the Agent slot to qualify independently.
        let startup = state.agent_startup.get(&before.id);
        let open_recorded =
            startup.is_some_and(|state| state.open.is_some() || state.publication.is_some());
        let never_opened = before.has_no_runtime_effects()
            && before.work.original_open.is_none()
            && before.work.worktree_recoveries.is_empty()
            && before.work.cleanup_not_before.is_none()
            && before.work.pre_restart_command_order.is_none()
            && startup.is_none_or(|state| state.receiver_epoch.is_none());
        if !open_recorded && !never_opened {
            return Err(SandboxStoreError::Conflict);
        }
    }
    let worktree_removal =
        crate::sandbox::store::memory::agent_lifecycle::startup::offline_worktree_materialization(
            state, &before, workspace, tree,
        )?
        .map(|key| (key, tree.path.clone()));
    let stop_reason = if before.status == AgentStatus::Stopping {
        let stop = before.operation_lease().filter(|lease| {
            lease.op_kind == MajorOpKind::StopAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence > 0
        });
        Some(
            before
                .requested_stop_reason
                .clone()
                .filter(|_| stop.is_some())
                .ok_or(SandboxStoreError::Conflict)?,
        )
    } else {
        None
    };
    // The parent's proved suspension already quiesced these Agents. Project
    // that status inside the candidate so Delete can use the canonical transition.
    let target = if matches!(
        before.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) {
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
        .filter(|lease| {
            lease.op_kind == MajorOpKind::DeleteAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence > 0
        })
        .cloned()
        .ok_or(SandboxStoreError::Conflict)?;
    if agent.status != AgentStatus::Deleting {
        return Err(SandboxStoreError::Conflict);
    }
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
    if tree.workspace_id != workspace.id || tree.agent_id.as_ref() != Some(&agent.id) {
        return Err(SandboxStoreError::Conflict);
    }
    if tree.status != WorktreeStatus::Removed {
        tree.status = WorktreeStatus::Removed;
        tree.revision = tree
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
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
    use crate::sandbox::{AgentOperationRecord, FirstMessageDelivery, FirstMessageFailure};

    let conversation = &mut agent.conversation;
    conversation.turn_timeout = None;
    conversation.queued_messages.clear();
    if conversation
        .operation
        .as_ref()
        .is_some_and(AgentOperationRecord::blocks_dispatch)
    {
        conversation.operation = None;
    }
    let mut events = Vec::from_iter(conversation.interrupt_active_turn());
    if let Some(first) = conversation
        .first_message
        .as_mut()
        .filter(|first| !first.is_terminal())
    {
        let result = if first.state == FirstMessageDelivery::Queued {
            first.fail_startup(at.to_owned())
        } else {
            FirstMessageFailure::new(
                "owner_stopped",
                "the Agent stopped before the first message completed",
                false,
                at,
            )
            .and_then(|failure| first.fail(failure))
        };
        result.map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        events.push(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        });
    }
    Ok(events)
}

fn append_delete_history(
    state: &mut State,
    agent: &mut Agent,
    events: impl IntoIterator<Item = AgentLogKind>,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let logs = state.agent_logs.entry(agent.id.clone()).or_default();
    if logs.last().map_or(0, |entry| entry.seq) != agent.conversation.last_seq {
        return Err(SandboxStoreError::SequenceConflict);
    }
    for kind in events {
        let seq = agent
            .conversation
            .last_seq
            .checked_add(1)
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
