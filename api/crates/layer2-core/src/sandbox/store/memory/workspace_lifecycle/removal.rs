//! In-memory Workspace settlement and retained directory tombstones.

use super::super::super::workspace_worker::MemoryAgentDeleteWitness;
use super::super::super::WorkspaceDirectoryRemoval;
use super::*;
use cma_operation_runner::fenced_timeout::delete_settlement_rules::{
    delete_memory_witness_evidence, DeleteWitnessAgent, DeleteWitnessCheck, DeleteWitnessLog,
    DeleteWitnessParents,
};
use cma_operation_runner::removal::{
    removal_cascade, removal_child_belongs, removal_child_is_settled, removal_victims_match,
    ChildDeleteState, RemovalCascade, RemovalChildScope, RemovalVictims,
};

mod offline_child;
#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod victim_tests;
use offline_child::settle_offline_child;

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
    {
        return Err(SandboxStoreError::Conflict);
    }
    let valid = removal_victims_valid(state, claimed, effect)?;
    let terminal = valid && matched_victims_are_terminal(state, effect);
    let action = removal_cascade(valid, terminal, lease.phase == OpExecPhase::FencingRollback);
    match action {
        RemovalCascade::Refuse => return Err(SandboxStoreError::Conflict),
        RemovalCascade::WaitForFinality => return Ok(None),
        RemovalCascade::Terminal | RemovalCascade::StageChildControls => {}
    }
    let children: Vec<_> = effect
        .agents
        .iter()
        .map(|id| state.agents[id].clone())
        .collect();
    if matches!(action, RemovalCascade::Terminal) {
        return Ok(Some(children));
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

    let workspace_scope = RemovalChildScope {
        workspace_id: workspace.id.as_str(),
        sandbox_id: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
    };
    for child in children {
        let child_scope = RemovalChildScope {
            workspace_id: child.workspace_id.as_str(),
            sandbox_id: child.sandbox_id.as_str(),
            owner: child.owner.as_str(),
        };
        if !removal_child_belongs(workspace_scope, child_scope) {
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
    victims_match(state, workspace, effect) && matched_victims_are_terminal(state, effect)
}

fn matched_victims_are_terminal(state: &State, effect: &WorkspaceEffectState) -> bool {
    effect
        .agents
        .iter()
        .all(|id| qualified_child_delete(state, &state.agents[id]))
        && effect
            .worktrees
            .iter()
            .all(|id| state.worktrees[id].status == WorktreeStatus::Removed)
}

pub(super) fn validate_removal_victims(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> Result<(), SandboxStoreError> {
    if !removal_victims_valid(state, workspace, effect)? {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

fn removal_victims_valid(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> Result<bool, SandboxStoreError> {
    if state.worktrees.values().any(|tree| {
        tree.workspace_id == workspace.id
            && (tree.sandbox_id != workspace.sandbox_id || tree.owner != workspace.owner)
    }) || state.agents.values().any(|agent| {
        agent.workspace_id == workspace.id
            && (agent.sandbox_id != workspace.sandbox_id
                || agent.owner != workspace.owner
                || (agent.status != AgentStatus::Deleted
                    && state.worktrees.get(&agent.worktree_id).is_none_or(|tree| {
                        tree.workspace_id != workspace.id
                            || tree.agent_id.as_ref() != Some(&agent.id)
                    })))
    }) {
        return Err(SandboxStoreError::Corrupt(
            "workspace child lineage is inconsistent".into(),
        ));
    }
    Ok(victims_match(state, workspace, effect)
        && effect.agents.iter().all(|id| {
            let agent = &state.agents[id];
            agent.status != AgentStatus::Deleted || qualified_child_delete(state, agent)
        }))
}

pub(super) fn can_settle_offline(state: &State, effect: &WorkspaceEffectState) -> bool {
    effect.worktrees.iter().all(|id| {
        let tree = &state.worktrees[id];
        tree.status == WorktreeStatus::Removed
            || tree
                .agent_id
                .as_ref()
                .is_some_and(|agent| state.agents[agent].status != AgentStatus::Deleted)
    })
}

fn victims_match(state: &State, workspace: &Workspace, effect: &WorkspaceEffectState) -> bool {
    let (agents, worktrees) = workspace_victims(state, workspace);
    let same_victims = removal_victims_match(
        RemovalVictims {
            agents: &effect
                .agents
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            worktrees: &effect
                .worktrees
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
        },
        RemovalVictims {
            agents: &agents.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
            worktrees: &worktrees.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
        },
    );
    same_victims
        && effect.agents.iter().all(|id| {
            let agent = &state.agents[id];
            agent.sandbox_id == workspace.sandbox_id
                && agent.owner == workspace.owner
                && state.worktrees.get(&agent.worktree_id).is_some_and(|tree| {
                    tree.workspace_id == workspace.id && tree.agent_id.as_ref() == Some(id)
                })
        })
        && effect.worktrees.iter().all(|id| {
            let tree = &state.worktrees[id];
            tree.sandbox_id == workspace.sandbox_id
                && tree.owner == workspace.owner
                && tree.agent_id.as_ref().is_none_or(|agent_id| {
                    state.agents.get(agent_id).is_some_and(|agent| {
                        agent.workspace_id == workspace.id && agent.worktree_id == *id
                    })
                })
        })
}

fn qualified_child_delete(state: &State, agent: &Agent) -> bool {
    let Some(tree) = linked_removed_worktree(state, agent) else {
        return false;
    };
    if !removal_child_is_settled(ChildDeleteState {
        deleted: agent.status == AgentStatus::Deleted,
        has_operation: agent.operation_lease().is_some(),
        has_requested_stop: agent.requested_stop_reason.is_some(),
        has_active_turn: agent.conversation.active_turn.is_some(),
        work_settled: agent.work.is_settled(),
    }) || !terminal_delete_log(state, agent)
    {
        return false;
    }
    let Some(witness) = state.agent_delete_witnesses.get(&agent.id) else {
        return agent.operation_fence() == 0
            && agent
                .deleted_at
                .as_deref()
                .and_then(crate::seconds_from_rfc3339)
                .is_some();
    };
    witness.lease.op_fence > 0
        && agent.operation_fence() == witness.lease.op_fence
        && witness.lease.op_kind == MajorOpKind::DeleteAgent
        && witness.lease.phase == OpExecPhase::Executing
        && !witness.lease.op_id.is_empty()
        && (1..=witness.lease.op_fence).contains(&witness.lease.originating_fence())
        && witness.agent_revision == agent.revision
        && witness.worktree_id == tree.id
        && witness.worktree_revision == tree.revision
        && witness.terminal_seq == agent.conversation.last_seq
}

fn linked_removed_worktree<'a>(state: &'a State, agent: &Agent) -> Option<&'a Worktree> {
    state.worktrees.get(&agent.worktree_id).filter(|tree| {
        delete_memory_witness_evidence(DeleteWitnessCheck::Worktree {
            status: tree.status,
            agent: tree.agent_id.as_ref().map(AgentId::as_str),
            expected_agent: agent.id.as_str(),
            parents: DeleteWitnessParents {
                workspace: tree.workspace_id.as_str(),
                sandbox: tree.sandbox_id.as_str(),
                owner: tree.owner.as_str(),
            },
            expected_parents: DeleteWitnessParents {
                workspace: agent.workspace_id.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
            },
        })
    })
}

fn terminal_delete_log(state: &State, agent: &Agent) -> bool {
    let observed = state
        .agent_logs
        .get(&agent.id)
        .and_then(|log| log.last())
        .map(|entry| DeleteWitnessLog {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
            appended_at: entry.appended_at.as_str(),
            deleted: entry.kind == AgentLogKind::Deleted,
        });
    delete_memory_witness_evidence(DeleteWitnessCheck::Log {
        observed,
        agent: agent.id.as_str(),
        sequence: agent.conversation.last_seq,
        deleted_at: agent.deleted_at.as_deref(),
    })
}

pub(in crate::sandbox::store::memory) fn record_agent_delete_witness(
    state: &mut State,
    lease: &ActiveOpLease,
    agent: &Agent,
) -> Result<(), SandboxStoreError> {
    let executing = state
        .agents
        .get(&agent.id)
        .ok_or(SandboxStoreError::Conflict)?;
    let [previous, terminal] = [executing, agent].map(|record| DeleteWitnessAgent {
        status: record.status,
        revision: record.revision,
        worktree: record.worktree_id.as_str(),
        parents: DeleteWitnessParents {
            workspace: record.workspace_id.as_str(),
            sandbox: record.sandbox_id.as_str(),
            owner: record.owner.as_str(),
        },
        lease: record.operation_lease(),
    });
    if !delete_memory_witness_evidence(DeleteWitnessCheck::Agent {
        previous,
        terminal,
        claim: lease,
        terminal_fence: agent.operation_fence(),
    }) || !terminal_delete_log(state, agent)
    {
        return Err(SandboxStoreError::Conflict);
    }
    let tree = linked_removed_worktree(state, agent).ok_or(SandboxStoreError::Conflict)?;
    let witness = MemoryAgentDeleteWitness {
        lease: lease.clone(),
        agent_revision: agent.revision,
        worktree_id: tree.id.clone(),
        worktree_revision: tree.revision,
        terminal_seq: agent.conversation.last_seq,
    };
    state
        .agent_delete_witnesses
        .insert(agent.id.clone(), witness);
    Ok(())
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
    if parent.owner != workspace.owner
        || !matches!(
            parent.status,
            SandboxStatus::Paused | SandboxStatus::Retired
        )
    {
        return Err(SandboxStoreError::SandboxNotReady);
    }
    let effect = state
        .workspace_effects
        .get(&workspace.id)
        .ok_or(SandboxStoreError::Conflict)?;
    if workspace.status != WorkspaceStatus::Removing {
        return Err(SandboxStoreError::Conflict);
    }
    validate_removal_victims(state, workspace, effect)?;
    let terminal = victims_are_terminal(state, workspace, effect);
    if parent.status == SandboxStatus::Retired {
        if !offline_parent(parent) || !terminal {
            return Err(SandboxStoreError::SandboxNotReady);
        }
        validate_removal_lease(workspace, effect)?;
        return finish_memory_removal(state, workspace, at);
    }
    if !offline_parent(parent)
        || !can_settle_offline(state, effect)
        || (!terminal && effect.lease.phase != OpExecPhase::Executing)
    {
        return Ok(workspace.clone());
    }
    validate_removal_lease(workspace, effect)?;

    let mut candidate = state.clone();
    let mut effect = effect.clone();
    let mut paths = workspace.removal_directory_paths(
        effect.agents.iter().map(|id| &state.agents[id]),
        effect.worktrees.iter().map(|id| &state.worktrees[id]),
    )?;
    let home_identity = retained_home_identity(parent)?;
    if !terminal {
        for id in &effect.agents {
            let agent = candidate.agents[id].clone();
            if agent.status != AgentStatus::Deleted {
                paths.extend(settle_offline_child(&mut candidate, workspace, agent, at)?);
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

fn validate_removal_lease(
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> Result<(), SandboxStoreError> {
    if !workspace.has_valid_removal_lease(&effect.lease)
        || effect.lease.originating_fence() != effect.originating_fence
    {
        return Err(SandboxStoreError::Conflict);
    }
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
