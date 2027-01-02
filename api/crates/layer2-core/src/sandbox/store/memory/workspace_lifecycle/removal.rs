//! In-memory Workspace settlement and retained directory tombstones.

use super::super::super::workspace_worker::MemoryAgentDeleteWitness;
use super::super::super::WorkspaceDirectoryRemoval;
use super::*;
use crate::sandbox::lifecycle::OpExecPhase;
use cma_operation_runner::fenced_timeout::delete_settlement_rules::{
    delete_memory_witness_evidence, DeleteWitnessAgent, DeleteWitnessCheck, DeleteWitnessLog,
    DeleteWitnessParents,
};
use cma_operation_runner::fenced_timeout::remove_workspace_rules::{
    memory_removal_child_terminal, memory_removal_may_advance, memory_removal_offline,
    memory_removal_parent_stopped, removal_offline_eligible, MemoryRemovalAgent,
    MemoryRemovalCascade, MemoryRemovalLog, MemoryRemovalOffline, MemoryRemovalOfflineParent,
    MemoryRemovalWitness, MemoryRemovalWorktree, RemovalParent,
};
use cma_operation_runner::fenced_timeout::workspace_removal_terminal::{
    memory_offline_children, memory_removal_agent_evidence, memory_removal_evidence,
    memory_removal_lease, memory_removal_roster, memory_removal_terminal_input,
    memory_retained_action, workspace_terminal_victims, MemoryOfflineWorktree,
    MemoryRemovalEvidence, MemoryRemovalRoster, MemoryRetainedAction, MemoryRetainedObservation,
    ObservedRemovalAgent, ObservedRemovalWorktree, RemovalAgentLink, RemovalWorktreeLink,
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

// formal: blocked — Read the actual parents and victim rows before child effects. | Locked store rows and child controls | The Runner checks phase, lineage, terminal evidence and cascade selection. | active_workspace_removal_orders_victim_validation_and_child_controls
pub(super) fn advance_active_removal(
    state: &mut State,
    claimed: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
    let now = workspace_clock_ms()?;
    let effect = check_memory_operation(state, claimed, lease, now)?;
    if !memory_removal_may_advance(MemoryRemovalCascade {
        status: parent.status,
        sandbox: parent.id.as_str(),
        owner: parent.owner.as_str(),
        workspace_sandbox: claimed.sandbox_id.as_str(),
        workspace_owner: claimed.owner.as_str(),
        capturing: parent.lifecycle.checkpoint_capture.is_some(),
        parent_unchanged: state.sandboxes.get(&parent.id) == Some(parent),
        phase: lease.phase,
        kind: lease.op_kind,
        now_ms: now,
        deadline_ms: lease.deadline_at_ms,
        target_present: effect.target.is_some(),
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    let roster = observed_claimed_roster(state, claimed, effect);
    let valid = claimed_roster_evidence(state, effect, roster, false)?;
    let terminal = matches!(
        memory_removal_terminal_input(valid),
        MemoryRemovalEvidence::Read
    ) && matched_claimed_victims_are_terminal(state, effect);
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
        .all(|id| qualified_admission_child_delete(state, &state.agents[id]))
        && effect
            .worktrees
            .iter()
            .all(|id| state.worktrees[id].status == WorktreeStatus::Removed)
}

// formal: blocked — Read the locked roster and qualify the terminal rows of the current claimed removal. | Locked store rows | Require the exact admitted set before asking the Runner fold for terminal evidence. | workspace_removal_requires_the_guarded_memory_delete_publication
pub(super) fn claimed_victims_are_terminal(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> bool {
    let roster = observed_claimed_roster(state, workspace, effect);
    matches!(
        claimed_roster_evidence(state, effect, roster, true),
        Ok(true)
    )
}

// formal: blocked — Borrow the exact locked victims and read the original Delete evidence and Worktree status for each selected ID. | Locked store rows, witness and timestamp decoder | The Runner fold stops at the first refusal and reads Worktrees only after all Agents qualify. | workspace_removal_requires_the_guarded_memory_delete_publication
fn matched_claimed_victims_are_terminal(state: &State, effect: &WorkspaceEffectState) -> bool {
    workspace_terminal_victims(
        &effect.agents,
        &effect.worktrees,
        |id| qualified_child_delete(state, &state.agents[id]),
        |id| state.worktrees[id].status,
    )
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
            agent.status != AgentStatus::Deleted || qualified_admission_child_delete(state, agent)
        }))
}

// formal: blocked — Borrow the complete Workspace roster and both optional links under the store lock. | Locked aggregate rows and ordered ID projection | Send actual scope, status and backlinks from those rows to the Runner before reading terminal evidence. | active_workspace_removal_orders_victim_validation_and_child_controls
fn observed_claimed_roster(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> MemoryRemovalRoster {
    let mut agents = state
        .agents
        .values()
        .filter(|agent| agent.workspace_id == workspace.id)
        .map(|agent| ObservedRemovalAgent {
            id: agent.id.as_str(),
            scope: RemovalChildScope {
                workspace_id: agent.workspace_id.as_str(),
                sandbox_id: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
            },
            status: agent.status,
            worktree: state
                .worktrees
                .get(&agent.worktree_id)
                .map(|tree| RemovalAgentLink {
                    workspace: tree.workspace_id.as_str(),
                    agent: tree.agent_id.as_ref().map(AgentId::as_str),
                }),
        })
        .collect::<Vec<_>>();
    let mut worktrees = state
        .worktrees
        .values()
        .filter(|tree| tree.workspace_id == workspace.id)
        .map(|tree| ObservedRemovalWorktree {
            id: tree.id.as_str(),
            scope: RemovalChildScope {
                workspace_id: tree.workspace_id.as_str(),
                sandbox_id: tree.sandbox_id.as_str(),
                owner: tree.owner.as_str(),
            },
            expects_agent: tree.agent_id.is_some(),
            agent: tree
                .agent_id
                .as_ref()
                .and_then(|id| state.agents.get(id))
                .map(|agent| RemovalWorktreeLink {
                    workspace: agent.workspace_id.as_str(),
                    worktree: agent.worktree_id.as_str(),
                }),
        })
        .collect::<Vec<_>>();
    agents.sort_unstable_by(|left, right| left.id.cmp(right.id));
    worktrees.sort_unstable_by(|left, right| left.id.cmp(right.id));
    memory_removal_roster(
        RemovalChildScope {
            workspace_id: workspace.id.as_str(),
            sandbox_id: workspace.sandbox_id.as_str(),
            owner: workspace.owner.as_str(),
        },
        RemovalVictims {
            agents: &effect
                .agents
                .iter()
                .map(AgentId::as_str)
                .collect::<Vec<_>>(),
            worktrees: &effect
                .worktrees
                .iter()
                .map(WorktreeId::as_str)
                .collect::<Vec<_>>(),
        },
        &agents,
        &worktrees,
    )
}

// formal: blocked — Read the original Delete proofs only after the locked roster agrees. | Locked Agent and Worktree rows | The Runner keeps corrupt lineage distinct from drift and qualifies the entire ordered evidence. | active_workspace_removal_orders_victim_validation_and_child_controls
fn claimed_roster_evidence(
    state: &State,
    effect: &WorkspaceEffectState,
    roster: MemoryRemovalRoster,
    terminal_only: bool,
) -> Result<bool, SandboxStoreError> {
    let evidence = match memory_removal_evidence(roster, None) {
        MemoryRemovalEvidence::Corrupt => {
            return Err(SandboxStoreError::Corrupt(
                "workspace child lineage is inconsistent".into(),
            ))
        }
        MemoryRemovalEvidence::Conflict => return Ok(false),
        MemoryRemovalEvidence::Read => {
            if terminal_only {
                matched_claimed_victims_are_terminal(state, effect)
            } else {
                workspace_terminal_victims(
                    &effect.agents,
                    &effect.worktrees[..0],
                    |id| {
                        let agent = &state.agents[id];
                        let evidence = matches!(
                            memory_removal_agent_evidence(agent.status, None),
                            MemoryRemovalEvidence::Read
                        )
                        .then(|| qualified_child_delete(state, agent));
                        matches!(
                            memory_removal_agent_evidence(agent.status, evidence),
                            MemoryRemovalEvidence::Accepted
                        )
                    },
                    |id| state.worktrees[id].status,
                )
            }
        }
        MemoryRemovalEvidence::Accepted => unreachable!("the locked evidence has not been read"),
    };
    Ok(matches!(
        memory_removal_evidence(roster, Some(evidence)),
        MemoryRemovalEvidence::Accepted
    ))
}

// formal: blocked — Project the claimed Worktrees and their linked Agent status under the lock. | Locked map access | The Runner checks whether every Worktree can be settled offline. | claimed_paused_removal_settles_an_eligible_child
fn claimed_children_can_settle_offline(state: &State, effect: &WorkspaceEffectState) -> bool {
    let worktrees = effect
        .worktrees
        .iter()
        .map(|id| {
            let tree = &state.worktrees[id];
            MemoryOfflineWorktree {
                status: tree.status,
                linked_agent: tree
                    .agent_id
                    .as_ref()
                    .and_then(|id| state.agents.get(id))
                    .map(|agent| agent.status),
            }
        })
        .collect::<Vec<_>>();
    memory_offline_children(&worktrees)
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

// formal: blocked — Read the original pre-claim child evidence under the store lock. | Locked store rows and historical timestamp decoder | Check the linked Worktree and settled Delete log before reading the witness or parsing a historical timestamp. | workspace_removal_requires_the_guarded_memory_delete_publication
fn qualified_admission_child_delete(state: &State, agent: &Agent) -> bool {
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

// formal: blocked — Project the Agent, its linked Worktree, last log and Delete witness under the lock. | Locked store rows and historical timestamp parser | Give each original observation to the Runner terminal rule. | workspace_removal_requires_the_guarded_memory_delete_publication
fn qualified_child_delete(state: &State, agent: &Agent) -> bool {
    let tree = state
        .worktrees
        .get(&agent.worktree_id)
        .map(|tree| MemoryRemovalWorktree {
            id: tree.id.as_str(),
            scope: RemovalChildScope {
                workspace_id: tree.workspace_id.as_str(),
                sandbox_id: tree.sandbox_id.as_str(),
                owner: tree.owner.as_str(),
            },
            agent: tree.agent_id.as_ref().map(|id| id.as_str()),
            revision: tree.revision,
            removed: tree.status == WorktreeStatus::Removed,
        });
    let log = state
        .agent_logs
        .get(&agent.id)
        .and_then(|log| log.last())
        .map(|entry| MemoryRemovalLog {
            agent: entry.agent_id.as_str(),
            seq: entry.seq,
            appended_at: &entry.appended_at,
            deleted: entry.kind == AgentLogKind::Deleted,
        });
    let witness = match state.agent_delete_witnesses.get(&agent.id) {
        Some(witness) => MemoryRemovalWitness::Numbered {
            lease: &witness.lease,
            agent_revision: witness.agent_revision,
            worktree: witness.worktree_id.as_str(),
            worktree_revision: witness.worktree_revision,
            terminal_seq: witness.terminal_seq,
        },
        None => MemoryRemovalWitness::Historical {
            parsed_deleted_at: agent
                .deleted_at
                .as_deref()
                .and_then(crate::seconds_from_rfc3339),
        },
    };
    memory_removal_child_terminal(
        MemoryRemovalAgent {
            id: agent.id.as_str(),
            scope: RemovalChildScope {
                workspace_id: agent.workspace_id.as_str(),
                sandbox_id: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
            },
            revision: agent.revision,
            fence: agent.operation_fence(),
            terminal_seq: agent.conversation.last_seq,
            deleted_at: agent.deleted_at.as_deref(),
            settled: ChildDeleteState {
                deleted: agent.status == AgentStatus::Deleted,
                has_operation: agent.operation_lease().is_some(),
                has_requested_stop: agent.requested_stop_reason.is_some(),
                has_active_turn: agent.conversation.active_turn.is_some(),
                work_settled: agent.work.is_settled(),
            },
        },
        tree,
        log,
        witness,
    )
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

    let (candidate, removed) = settle_retained_removal(
        state,
        workspace,
        parent,
        effect,
        at,
        terminal,
        RetainedRemoval::Admission,
    )?;
    *state = candidate;
    Ok(removed)
}

// formal: blocked — Read physical finality and exact victims from the locked state. | Locked store rows and retained Home validation | The Runner selects the offline route before terminal or tombstone writes. | claimed_workspace_removal_offline_settlement
pub(super) fn settle_claimed_offline_memory(
    state: &mut State,
    workspace: &Workspace,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    let parent = state
        .sandboxes
        .get(&workspace.sandbox_id)
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    if !removal_offline_eligible(
        Some(RemovalParent {
            status: parent.status,
            owner: parent.owner.as_str(),
            capturing: parent.lifecycle.checkpoint_capture.is_some(),
            archive_pending: parent.retirement_archive_pending(),
        }),
        workspace.owner.as_str(),
    ) {
        return Err(SandboxStoreError::SandboxNotReady);
    }
    let effect = state
        .workspace_effects
        .get(&workspace.id)
        .ok_or(SandboxStoreError::Conflict)?;
    if workspace.status != WorkspaceStatus::Removing {
        return Err(SandboxStoreError::Conflict);
    }
    let roster = observed_claimed_roster(state, workspace, effect);
    if !claimed_roster_evidence(state, effect, roster, false)? {
        return Err(SandboxStoreError::Conflict);
    }
    let terminal = claimed_roster_evidence(state, effect, roster, true)?;
    let stopped = memory_removal_parent_stopped(
        MemoryRemovalOfflineParent {
            status: parent.status,
            has_runtime: parent.runtime.is_some(),
            has_in_flight_operation: parent.in_flight_operation().is_some(),
            has_reserved_runtime: parent.lifecycle.runtime_provision.is_some(),
            has_capture: parent.lifecycle.checkpoint_capture.is_some(),
            archive_pending: parent.retirement_archive_pending(),
            has_home_attachment: parent
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .is_some(),
            lease: parent.operation_lease(),
            retired_at: parent.retired_at.as_deref(),
        },
        || parent.validate().is_ok(),
    );
    let eligible_children = matches!(
        memory_retained_action(MemoryRetainedObservation::Parent {
            status: parent.status,
            stopped,
        }),
        MemoryRetainedAction::ReadOfflineChildren
    ) && claimed_children_can_settle_offline(state, effect);
    match memory_removal_offline(
        parent.status,
        effect.lease.phase,
        stopped,
        terminal,
        eligible_children,
    ) {
        MemoryRemovalOffline::Refuse => return Err(SandboxStoreError::SandboxNotReady),
        MemoryRemovalOffline::Wait => return Ok(workspace.clone()),
        MemoryRemovalOffline::FinishRetired => {
            validate_claimed_removal_lease(workspace, effect)?;
            return finish_memory_removal(state, workspace, at);
        }
        MemoryRemovalOffline::SettleRetained => {}
    }
    validate_claimed_removal_lease(workspace, effect)?;

    let (candidate, removed) = settle_retained_removal(
        state,
        workspace,
        parent,
        effect,
        at,
        terminal,
        RetainedRemoval::Claimed,
    )?;
    *state = candidate;
    Ok(removed)
}

#[derive(Clone, Copy)]
enum RetainedRemoval {
    Admission,
    Claimed,
}

// formal: blocked — Apply retained-home directory and terminal writes to one candidate under the lock. | Locked state and retained Home | Execute the Runner child selections in order and publish after the exact terminal recheck. | claimed_workspace_removal_offline_settlement
fn settle_retained_removal(
    state: &State,
    workspace: &Workspace,
    parent: &Sandbox,
    effect: &WorkspaceEffectState,
    at: &str,
    terminal: bool,
    route: RetainedRemoval,
) -> Result<(State, Workspace), SandboxStoreError> {
    let mut candidate = state.clone();
    let mut effect = effect.clone();
    let mut paths = workspace.removal_directory_paths(
        effect.agents.iter().map(|id| &state.agents[id]),
        effect.worktrees.iter().map(|id| &state.worktrees[id]),
    )?;
    let home_identity = retained_home_identity(parent)?;
    let settle_children = match route {
        RetainedRemoval::Admission => !terminal,
        RetainedRemoval::Claimed => matches!(
            memory_retained_action(MemoryRetainedObservation::Initial { terminal }),
            MemoryRetainedAction::ReadChildren
        ),
    };
    if settle_children {
        for id in &effect.agents {
            let agent = candidate.agents[id].clone();
            let settle_child = match route {
                RetainedRemoval::Admission => agent.status != AgentStatus::Deleted,
                RetainedRemoval::Claimed => matches!(
                    memory_retained_action(MemoryRetainedObservation::Child(agent.status)),
                    MemoryRetainedAction::SettleChild
                ),
            };
            if settle_child {
                paths.extend(settle_offline_child(&mut candidate, workspace, agent, at)?);
            }
        }
    }
    let publish = match route {
        RetainedRemoval::Admission => victims_are_terminal(&candidate, workspace, &effect),
        RetainedRemoval::Claimed => matches!(
            memory_retained_action(MemoryRetainedObservation::Rechecked(
                claimed_victims_are_terminal(&candidate, workspace, &effect)
            )),
            MemoryRetainedAction::Publish
        ),
    };
    if !publish {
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
    Ok((candidate, removed))
}

// formal: blocked — Decode the claimed Workspace operation before confirming its retained origin. | Workspace operation ID decoder | Compare the original effect fence on the same lease. | claimed_workspace_removal_offline_settlement
fn validate_claimed_removal_lease(
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> Result<(), SandboxStoreError> {
    if !memory_removal_lease(
        workspace.has_valid_removal_lease(&effect.lease),
        &effect.lease,
        effect.originating_fence,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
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

// formal: blocked — Settle the detached Workspace clone and carry it through the ordered memory terminal write. | Locked aggregate and event collections | Only a successful transition authorizes the exact event; only its successful append authorizes installing the candidate. | sandbox::store::memory::workspace_lifecycle::renewal_tests::memory_terminal_frame_appends_before_installing_the_row, sandbox::store::memory::workspace_lifecycle::renewal_tests::workspace_removal_first_memory_pin_requires_a_live_deadline
pub(super) fn finish_memory_effect(
    state: &mut State,
    mut workspace: Workspace,
    status: WorkspaceStatus,
    failure: Option<TypedFailure>,
    at: &str,
    event: SandboxEventKind,
) -> Result<Workspace, SandboxStoreError> {
    use cma_operation_runner::fenced_timeout::create_workspace_memory_finish::{
        memory_terminal_write, MemoryTerminalAction, MemoryTerminalObservation,
    };
    workspace.work.reset_schedule(at.to_owned());
    workspace.hydrate_operation_lease(None);
    let transition = workspace
        .transition(status, at.to_owned(), failure)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()));
    let (workspace, event) = match memory_terminal_write(MemoryTerminalObservation::Transition {
        workspace,
        event,
        result: transition,
    }) {
        MemoryTerminalAction::Append { workspace, event } => (workspace, event),
        MemoryTerminalAction::Refuse(error) => return Err(error),
        MemoryTerminalAction::Install(_) => {
            unreachable!("a transition is not an event acknowledgment")
        }
    };
    let appended = append_sandbox_event(state, &workspace.sandbox_id, at.to_owned(), event);
    let workspace = match memory_terminal_write(MemoryTerminalObservation::Appended {
        workspace,
        result: appended,
    }) {
        MemoryTerminalAction::Install(workspace) => workspace,
        MemoryTerminalAction::Refuse(error) => return Err(error),
        MemoryTerminalAction::Append { .. } => {
            unreachable!("an event acknowledgment cannot request another append")
        }
    };
    state
        .workspaces
        .insert(workspace.id.clone(), workspace.clone());
    Ok(workspace)
}
