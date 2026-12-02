//! In-memory Workspace settlement and retained directory tombstones.

use super::super::super::WorkspaceDirectoryRemoval;
use super::*;

impl InMemorySandboxStore {
    /// Read incarnation-bound removals for the Sandbox's current retained home.
    pub fn pending_workspace_removal_paths(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<(String, String)>, SandboxStoreError> {
        let state = self.lock();
        let current = state
            .sandboxes
            .get(&sandbox.id)
            .filter(|current| {
                current.owner == sandbox.owner
                    && current.revision == sandbox.revision
                    && current.status == sandbox.status
                    && current.lifecycle.home == sandbox.lifecycle.home
                    && current.status != SandboxStatus::Retired
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let home_identity = retained_home_identity(current)?;
        let mut paths = Vec::new();
        for (id, effect) in &state.workspace_effects {
            if let Some(removal) = effect.directory_removal.as_ref().filter(|removal| {
                removal.home_identity == home_identity
                    && state.workspaces.get(id).is_some_and(|workspace| {
                        workspace.sandbox_id == current.id && workspace.owner == current.owner
                    })
            }) {
                paths.extend(removal.paths.iter().cloned());
            }
        }
        paths.sort_unstable();
        paths.dedup();
        Ok(paths)
    }
}

pub(super) fn workspace_victims(
    state: &State,
    workspace: &Workspace,
) -> (Vec<AgentId>, Vec<WorktreeId>) {
    let mut agents = state
        .agents
        .values()
        .filter(|agent| agent.workspace_id == workspace.id)
        .map(|agent| agent.id.clone())
        .collect::<Vec<_>>();
    let mut worktrees = state
        .worktrees
        .values()
        .filter(|worktree| worktree.workspace_id == workspace.id)
        .map(|worktree| worktree.id.clone())
        .collect::<Vec<_>>();
    agents.sort_unstable();
    worktrees.sort_unstable();
    (agents, worktrees)
}

pub(super) fn advance_active_removal(
    state: &mut State,
    claimed: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
    let now = workspace_clock_ms()?;
    let effect = check_memory_operation(state, claimed, lease, now)?;
    if lease.op_kind != MajorOpKind::RemoveWorkspace
        || (lease.phase == OpExecPhase::Executing && lease.deadline_at_ms <= now)
        || (lease.phase == OpExecPhase::FencingRollback && effect.target.is_none())
        || parent.status != SandboxStatus::Active
        || parent.id != claimed.sandbox_id
        || parent.owner != claimed.owner
        || parent.lifecycle.checkpoint_capture.is_some()
        || state.sandboxes.get(&parent.id) != Some(parent)
        || workspace_victims(state, claimed) != (effect.agents.clone(), effect.worktrees.clone())
    {
        return Err(SandboxStoreError::Conflict);
    }
    let children: Vec<_> = effect
        .agents
        .iter()
        .map(|id| state.agents[id].clone())
        .collect();
    if victims_are_terminal(state, claimed, effect) {
        return Ok(Some(children));
    }
    if lease.phase == OpExecPhase::FencingRollback {
        return Ok(None);
    }
    let mut candidate = state.clone();
    stage_active_child_controls(&mut candidate, claimed, &children, at)?;
    *state = candidate;
    Ok(None)
}

fn stage_active_child_controls(
    state: &mut State,
    workspace: &Workspace,
    children: &[Agent],
    at: &str,
) -> Result<(), SandboxStoreError> {
    use super::super::agent_control::{
        stage_workspace_removal_delete, stage_workspace_removal_stop,
    };
    use crate::sandbox::store::{AgentControlTarget, AgentDeleteRequest, AgentStopRequest};
    use crate::sandbox::AgentStopReason;

    for child in children {
        if child.workspace_id != workspace.id
            || child.sandbox_id != workspace.sandbox_id
            || child.owner != workspace.owner
        {
            return Err(SandboxStoreError::Conflict);
        }
        let target = AgentControlTarget::from(child);
        let result = match Workspace::removal_agent_action(SandboxStatus::Active, child.status) {
            Some(MajorOpKind::StopAgent) => stage_workspace_removal_stop(
                state,
                AgentStopRequest {
                    target,
                    reason: AgentStopReason::Owner,
                    requested_at: at.to_owned(),
                },
            ),
            Some(MajorOpKind::DeleteAgent) => stage_workspace_removal_delete(
                state,
                AgentDeleteRequest {
                    target,
                    requested_at: at.to_owned(),
                },
            ),
            _ => continue,
        };
        result.map_err(child_control_error)?;
    }
    Ok(())
}

pub(super) fn victims_are_terminal(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> bool {
    let (agents, worktrees) = workspace_victims(state, workspace);
    agents == effect.agents
        && worktrees == effect.worktrees
        && agents.iter().all(|id| {
            state.agents.get(id).is_some_and(|agent| {
                agent.sandbox_id == workspace.sandbox_id
                    && agent.owner == workspace.owner
                    && agent.status == AgentStatus::Deleted
            })
        })
        && worktrees.iter().all(|id| {
            state.worktrees.get(id).is_some_and(|worktree| {
                worktree.sandbox_id == workspace.sandbox_id
                    && worktree.owner == workspace.owner
                    && worktree.status == WorktreeStatus::Removed
            })
        })
}

pub(super) fn offline_parent(parent: &Sandbox) -> bool {
    if parent.runtime.is_some()
        || parent.in_flight_operation().is_some()
        || parent.lifecycle.runtime_provision.is_some()
        || parent.lifecycle.checkpoint_capture.is_some()
        || parent.retirement_archive_pending()
    {
        return false;
    }
    match parent.status {
        SandboxStatus::Paused => parent.workspace_offline_pause_fence().is_some(),
        SandboxStatus::Retired => parent.retired_at.is_some() && parent.validate().is_ok(),
        _ => false,
    }
}

pub(super) fn settle_offline_memory(
    state: &mut State,
    workspace: &Workspace,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    let parent = state
        .sandboxes
        .get(&workspace.sandbox_id)
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    if parent.owner != workspace.owner || !offline_parent(parent) {
        return Err(SandboxStoreError::SandboxNotReady);
    }
    let effect = state
        .workspace_effects
        .get(&workspace.id)
        .ok_or(SandboxStoreError::Conflict)?;
    if workspace.status != WorkspaceStatus::Removing
        || effect.lease.op_kind != MajorOpKind::RemoveWorkspace
        || workspace_victims(state, workspace) != (effect.agents.clone(), effect.worktrees.clone())
    {
        return Err(SandboxStoreError::Conflict);
    }
    if parent.status == SandboxStatus::Retired {
        if !victims_are_terminal(state, workspace, effect) {
            return Err(SandboxStoreError::Conflict);
        }
        return finish_memory_removal(state, workspace, at);
    }

    let mut candidate = state.clone();
    let mut effect = effect.clone();
    let paths = workspace.removal_directory_paths(
        effect.agents.iter().map(|id| &state.agents[id]),
        effect.worktrees.iter().map(|id| &state.worktrees[id]),
    )?;
    let home_identity = retained_home_identity(parent)?;
    if !victims_are_terminal(&candidate, workspace, &effect) {
        if effect.lease.phase != OpExecPhase::Executing {
            return Err(SandboxStoreError::Conflict);
        }
        for id in &effect.agents {
            let agent = candidate.agents[id].clone();
            if agent.status != AgentStatus::Deleted {
                settle_offline_child(&mut candidate, workspace, agent, at)?;
            }
        }
    }
    if !victims_are_terminal(&candidate, workspace, &effect) {
        return Err(SandboxStoreError::Conflict);
    }
    effect.directory_removal = Some(WorkspaceDirectoryRemoval {
        home_identity,
        paths,
    });
    let removed = finish_memory_removal(&mut candidate, workspace, at)?;
    candidate
        .workspace_effects
        .insert(removed.id.clone(), effect);
    *state = candidate;
    Ok(removed)
}

fn settle_offline_child(
    state: &mut State,
    workspace: &Workspace,
    before: Agent,
    at: &str,
) -> Result<(), SandboxStoreError> {
    use super::super::agent_control::stage_workspace_removal_delete;
    use crate::sandbox::store::{AgentControlResult, AgentControlTarget, AgentDeleteRequest};

    if (before.status != AgentStatus::Deleting
        && Workspace::removal_agent_action(SandboxStatus::Paused, before.status)
            != Some(MajorOpKind::DeleteAgent))
        || before.conversation.active_turn.is_some()
        || !before.conversation.queued_messages.is_empty()
    {
        return Err(SandboxStoreError::Conflict);
    }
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
    let staged = stage_workspace_removal_delete(
        state,
        AgentDeleteRequest {
            target: AgentControlTarget::from(&before),
            requested_at: at.to_owned(),
        },
    )
    .map_err(child_control_error)?;
    let mut agent = match staged {
        AgentControlResult::Scheduled(agent) | AgentControlResult::Existing(agent) => agent,
    };
    if agent.status != AgentStatus::Deleting
        || !agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::DeleteAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence > 0
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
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
    let logs = state.agent_logs.entry(agent.id.clone()).or_default();
    let last = logs.last().map_or(0, |entry| entry.seq);
    if last != agent.conversation.last_seq {
        return Err(SandboxStoreError::SequenceConflict);
    }
    let seq = last
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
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
    agent.conversation.last_seq = seq;
    logs.push(AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: at.to_owned(),
        kind: AgentLogKind::Deleted,
    });
    let agent_id = agent.id.clone();
    state.agents.insert(agent_id.clone(), agent);
    append_sandbox_event(
        state,
        &workspace.sandbox_id,
        at.to_owned(),
        SandboxEventKind::AgentDeleted { agent_id },
    )?;
    Ok(())
}

fn child_control_error(error: super::super::super::AgentControlStoreError) -> SandboxStoreError {
    use super::super::super::AgentControlStoreError;
    match error {
        AgentControlStoreError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
        AgentControlStoreError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
        _ => SandboxStoreError::Conflict,
    }
}

fn retained_home_identity(parent: &Sandbox) -> Result<String, SandboxStoreError> {
    parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) fn finish_memory_removal(
    state: &mut State,
    workspace: &Workspace,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    finish_memory_effect(
        state,
        workspace.clone(),
        WorkspaceStatus::Removed,
        None,
        at,
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: workspace.id.clone(),
        },
    )
}

pub(super) fn finish_memory_effect(
    state: &mut State,
    mut workspace: Workspace,
    status: WorkspaceStatus,
    failure: Option<TypedFailure>,
    at: &str,
    event: SandboxEventKind,
) -> Result<Workspace, SandboxStoreError> {
    workspace.work.reset_schedule(at.to_owned());
    workspace.hydrate_operation_lease(None);
    workspace
        .transition(status, at.to_owned(), failure)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    append_sandbox_event(state, &workspace.sandbox_id, at.to_owned(), event)?;
    state
        .workspaces
        .insert(workspace.id.clone(), workspace.clone());
    Ok(workspace)
}
