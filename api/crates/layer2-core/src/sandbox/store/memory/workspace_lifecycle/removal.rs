//! In-memory Workspace settlement and retained directory tombstones.

use super::super::super::workspace_worker::MemoryAgentDeleteWitness;
use super::super::super::WorkspaceDirectoryRemoval;
use super::*;
use crate::sandbox::lifecycle::OpExecPhase;
use crate::sandbox::AgentSkillInstallStatus;
use cma_operation_runner::fenced_timeout::delete_settlement_rules::{
    DeleteWitnessAgent, DeleteWitnessCheck, DeleteWitnessLog, DeleteWitnessParents,
    delete_memory_witness_evidence,
};
use cma_operation_runner::fenced_timeout::remove_workspace_child_work::{
    RemovalSkillStatus, claimed_removal_child_work_settled,
};
use cma_operation_runner::fenced_timeout::remove_workspace_claimed_memory::{
    ActiveRemovalChildAction, RemovalEvidenceMode, RemovalEvidenceRead,
    active_removal_child_action, removal_evidence_read, removal_roster_member,
    removal_terminal_answer,
};
use cma_operation_runner::fenced_timeout::remove_workspace_offline::{
    RemovalHomeError, removal_home_identity,
};
use cma_operation_runner::fenced_timeout::remove_workspace_rules::{
    MemoryRemovalAgent, MemoryRemovalCascade, MemoryRemovalLog, MemoryRemovalOffline,
    MemoryRemovalOfflineParent, MemoryRemovalWitness, MemoryRemovalWorktree, RemovalParent,
    memory_removal_child_terminal, memory_removal_may_advance, memory_removal_offline,
    memory_removal_parent_stopped, removal_offline_eligible,
};
use cma_operation_runner::fenced_timeout::remove_workspace_store::{
    memory_removal_locked_parent, removal_cascade_in_phase, removal_offline_effect,
};
use cma_operation_runner::fenced_timeout::workspace_removal_terminal::{
    MemoryOfflineWorktree, MemoryRemovalEvidence, MemoryRemovalRoster, MemoryRetainedAction,
    MemoryRetainedObservation, ObservedRemovalAgent, ObservedRemovalWorktree, RemovalAgentLink,
    RemovalWorktreeLink, memory_offline_children, memory_removal_agent_evidence,
    memory_removal_evidence, memory_removal_lease, memory_removal_roster,
    memory_removal_terminal_input, memory_retained_action, workspace_terminal_victims,
};
use cma_operation_runner::removal::{
    ChildDeleteState, RemovalCascade, RemovalChildScope, RemovalVictims, removal_child_is_settled,
    removal_victims_match,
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

// formal: open — The Runner selects exact locked parent, phase, roster and child actions.
// The locked staging projection reaches active_workspace_removal_orders_victim_validation_and_child_controls.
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
        parent_unchanged: memory_removal_locked_parent(
            state.sandboxes.get(&parent.id),
            parent,
            |observed, captured| observed == captured,
        ),
        phase: lease.phase,
        kind: lease.op_kind,
        now_ms: now,
        deadline_ms: lease.deadline_at_ms,
        target_present: effect.target.is_some(),
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    let roster = observed_claimed_roster(state, claimed, effect);
    let valid =
        claimed_roster_evidence(state, effect, roster, RemovalEvidenceMode::ValidateDeleted)?;
    let terminal = matches!(
        memory_removal_terminal_input(valid),
        MemoryRemovalEvidence::Read
    ) && matched_claimed_victims_are_terminal(state, effect);
    let action = removal_cascade_in_phase(valid, terminal, lease.phase);
    let children = || -> Vec<_> {
        effect
            .agents
            .iter()
            .map(|id| state.agents[id].clone())
            .collect()
    };
    match action {
        RemovalCascade::Refuse => Err(SandboxStoreError::Conflict),
        RemovalCascade::WaitForFinality => Ok(None),
        RemovalCascade::Terminal => Ok(Some(children())),
        RemovalCascade::StageChildControls => {
            let children = children();
            let mut candidate = state.clone();
            stage_active_child_controls(&mut candidate, claimed, &children, at)?;
            *state = candidate;
            Ok(None)
        }
    }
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
    use crate::sandbox::AgentStopReason;
    use crate::sandbox::store::{AgentControlTarget, AgentDeleteRequest, AgentStopRequest};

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
        let result = match active_removal_child_action(workspace_scope, child_scope, child.status) {
            ActiveRemovalChildAction::Conflict => return Err(SandboxStoreError::Conflict),
            ActiveRemovalChildAction::Skip => continue,
            ActiveRemovalChildAction::Stop => stage_workspace_removal_stop(
                state,
                AgentStopRequest {
                    target: AgentControlTarget::from(child),
                    reason: AgentStopReason::Owner,
                    requested_at: at.to_owned(),
                },
            ),
            ActiveRemovalChildAction::Delete => stage_workspace_removal_delete(
                state,
                AgentDeleteRequest {
                    target: AgentControlTarget::from(child),
                    requested_at: at.to_owned(),
                },
            ),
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

// formal: open — Use the complete locked roster and the terminal-only Runner answer. The native
// claimed_terminal_facade_refuses_drift_corruption_and_incomplete_finality reaches this adapter.
pub(super) fn claimed_victims_are_terminal(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> bool {
    let roster = observed_claimed_roster(state, workspace, effect);
    removal_terminal_answer(claimed_roster_evidence(
        state,
        effect,
        roster,
        RemovalEvidenceMode::ConfirmTerminal,
    ))
}

// formal: open — The Runner fold stops at the first refusal and reads Worktrees only after all Agents qualify. The locked callback projections use matched_claimed_victims_are_terminal_reads_agents_before_worktrees.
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

// formal: open — Select exact Workspace membership and order the original IDs with the proved
// UTF-8 comparator. The locked backlink projection reaches claimed_terminal_facade_refuses_drift_corruption_and_incomplete_finality.
fn observed_claimed_roster(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> MemoryRemovalRoster {
    let mut agents = state
        .agents
        .values()
        .filter(|agent| removal_roster_member(workspace.id.as_str(), agent.workspace_id.as_str()))
        .map(|agent| {
            (
                agent.id.as_str(),
                ObservedRemovalAgent {
                    id: agent.id.as_str(),
                    scope: RemovalChildScope {
                        workspace_id: agent.workspace_id.as_str(),
                        sandbox_id: agent.sandbox_id.as_str(),
                        owner: agent.owner.as_str(),
                    },
                    status: agent.status,
                    worktree: state.worktrees.get(&agent.worktree_id).map(|tree| {
                        RemovalAgentLink {
                            workspace: tree.workspace_id.as_str(),
                            agent: tree.agent_id.as_ref().map(AgentId::as_str),
                        }
                    }),
                },
            )
        })
        .collect::<Vec<_>>();
    let mut worktrees = state
        .worktrees
        .values()
        .filter(|tree| removal_roster_member(workspace.id.as_str(), tree.workspace_id.as_str()))
        .map(|tree| {
            (
                tree.id.as_str(),
                ObservedRemovalWorktree {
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
                },
            )
        })
        .collect::<Vec<_>>();
    cma_types::content_digest::order::sort_entries(&mut agents);
    cma_types::content_digest::order::sort_entries(&mut worktrees);
    let agents: Vec<_> = agents.into_iter().map(|(_, agent)| agent).collect();
    let worktrees: Vec<_> = worktrees.into_iter().map(|(_, tree)| tree).collect();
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

// formal: open — The Runner selects the exact evidence mode before any locked victim is read.
// The original Agent and Worktree observations reach active_workspace_removal_orders_victim_validation_and_child_controls.
fn claimed_roster_evidence(
    state: &State,
    effect: &WorkspaceEffectState,
    roster: MemoryRemovalRoster,
    mode: RemovalEvidenceMode,
) -> Result<bool, SandboxStoreError> {
    let evidence = match removal_evidence_read(roster, mode) {
        RemovalEvidenceRead::Corrupt => {
            return Err(SandboxStoreError::Corrupt(
                "workspace child lineage is inconsistent".into(),
            ));
        }
        RemovalEvidenceRead::Drift => return Ok(false),
        RemovalEvidenceRead::AllVictims => matched_claimed_victims_are_terminal(state, effect),
        RemovalEvidenceRead::DeletedAgents => workspace_terminal_victims(
            &effect.agents,
            &[],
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
            |id: &WorktreeId| state.worktrees[id].status,
        ),
    };
    Ok(matches!(
        memory_removal_evidence(roster, Some(evidence)),
        MemoryRemovalEvidence::Accepted
    ))
}

// formal: no decision — Project the claimed Worktrees and their linked Agent statuses for
// cma_operation_runner::fenced_timeout::workspace_removal_terminal::memory_offline_children.
// Witness: claimed_children_can_settle_offline_accepts_removed_or_a_live_agent.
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

// formal: open — Project the linked Worktree, last log, Delete witness and claimed child work into the Runner.
// Witness: workspace_removal_requires_the_guarded_memory_delete_publication.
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
                work_settled: claimed_removal_child_work_settled(
                    agent.operation_lease(),
                    agent.work.cleanup_debt.len(),
                    agent.work.cleanup_not_before.as_deref(),
                    agent.work.live_skills.last().map(|skill| match skill.status {
                        AgentSkillInstallStatus::Pending => RemovalSkillStatus::Pending,
                        AgentSkillInstallStatus::Installed => RemovalSkillStatus::Installed,
                        AgentSkillInstallStatus::Failed => RemovalSkillStatus::Failed,
                    }),
                ),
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
        victims_are_terminal,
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
    let effect = removal_offline_effect(workspace.status, state.workspace_effects.get(&workspace.id))
        .ok_or(SandboxStoreError::Conflict)?;
    let roster = observed_claimed_roster(state, workspace, effect);
    if !claimed_roster_evidence(state, effect, roster, RemovalEvidenceMode::ValidateDeleted)? {
        return Err(SandboxStoreError::Conflict);
    }
    let terminal =
        claimed_roster_evidence(state, effect, roster, RemovalEvidenceMode::ConfirmTerminal)?;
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
        claimed_victims_are_terminal,
    )?;
    *state = candidate;
    Ok(removed)
}

// formal: open — Execute the Runner child selections and publish only after the route's exact
// final check. The retained Home and locked writes reach claimed_workspace_removal_offline_settlement.
fn settle_retained_removal(
    state: &State,
    workspace: &Workspace,
    parent: &Sandbox,
    effect: &WorkspaceEffectState,
    at: &str,
    terminal: bool,
    recheck: fn(&State, &Workspace, &WorkspaceEffectState) -> bool,
) -> Result<(State, Workspace), SandboxStoreError> {
    let mut candidate = state.clone();
    let mut effect = effect.clone();
    let mut paths = workspace.removal_directory_paths(
        effect.agents.iter().map(|id| &state.agents[id]),
        effect.worktrees.iter().map(|id| &state.worktrees[id]),
    )?;
    let home_identity = retained_home_identity(parent)?;
    if matches!(
        memory_retained_action(MemoryRetainedObservation::Initial { terminal }),
        MemoryRetainedAction::ReadChildren
    ) {
        for id in &effect.agents {
            let agent = candidate.agents[id].clone();
            if matches!(
                memory_retained_action(MemoryRetainedObservation::Child(agent.status)),
                MemoryRetainedAction::SettleChild
            ) {
                paths.extend(settle_offline_child(&mut candidate, workspace, agent, at)?);
            }
        }
    }
    let terminal = recheck(&candidate, workspace, &effect);
    if !matches!(
        memory_retained_action(MemoryRetainedObservation::Rechecked(terminal)),
        MemoryRetainedAction::Publish
    ) {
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

// formal: no decision — Workspace::has_valid_removal_lease uses
// cma_operation_runner::fenced_timeout::remove_workspace_identity::scoped_removal_identity
// and cma_sandbox_domain::lease::valid_removal. Forward that answer, the same lease and
// its stored origin to cma_operation_runner::fenced_timeout::workspace_removal_terminal::memory_removal_lease.
// Witness: validate_claimed_removal_lease_requires_a_valid_lease_at_the_origin_fence.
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

// formal: open — The Runner classifies each original error tag and preserves both
// detail payloads. The shared adapter needs its containing native receipt.
fn child_control_error(error: super::super::super::AgentControlStoreError) -> SandboxStoreError {
    use super::super::super::AgentControlStoreError;
    use cma_operation_runner::fenced_timeout::remove_workspace_child_control::{
        RemovalChildControlError, RemovalChildControlFailure, removal_child_control_error,
    };

    let failure = match error {
        AgentControlStoreError::CreditRestricted => RemovalChildControlFailure::CreditRestricted,
        AgentControlStoreError::NotFound => RemovalChildControlFailure::NotFound,
        AgentControlStoreError::StatusConflict { .. } => RemovalChildControlFailure::StatusConflict,
        AgentControlStoreError::WorkConflict { .. } => RemovalChildControlFailure::WorkConflict,
        AgentControlStoreError::StopReasonConflict => {
            RemovalChildControlFailure::StopReasonConflict
        }
        AgentControlStoreError::Conflict => RemovalChildControlFailure::Conflict,
        AgentControlStoreError::RestartEvidenceRequired => {
            RemovalChildControlFailure::RestartEvidenceRequired
        }
        AgentControlStoreError::RestartTurnUnsettled => {
            RemovalChildControlFailure::RestartTurnUnsettled
        }
        AgentControlStoreError::WorktreeRecoveryConflict => {
            RemovalChildControlFailure::WorktreeRecoveryConflict
        }
        AgentControlStoreError::LimitReached { .. } => RemovalChildControlFailure::LimitReached,
        AgentControlStoreError::Corrupt(detail) => RemovalChildControlFailure::Corrupt(detail),
        AgentControlStoreError::Unavailable(detail) => {
            RemovalChildControlFailure::Unavailable(detail)
        }
    };
    match removal_child_control_error(failure) {
        RemovalChildControlError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
        RemovalChildControlError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
        RemovalChildControlError::Conflict => SandboxStoreError::Conflict,
    }
}

#[cfg(test)]
#[test]
fn child_control_error_preserves_each_detail_and_conflict() {
    use super::super::super::AgentControlStoreError;

    let corrupt = String::from("original malformed Agent record");
    let unavailable = String::from("original interrupted store read");
    assert_eq!(
        child_control_error(AgentControlStoreError::Corrupt(corrupt.clone())),
        SandboxStoreError::Corrupt(corrupt),
    );
    assert_eq!(
        child_control_error(AgentControlStoreError::Unavailable(unavailable.clone())),
        SandboxStoreError::Unavailable(unavailable),
    );
    for error in [
        AgentControlStoreError::CreditRestricted,
        AgentControlStoreError::NotFound,
        AgentControlStoreError::StatusConflict {
            status: AgentStatus::Stopped,
        },
        AgentControlStoreError::WorkConflict {
            op_kind: MajorOpKind::StartAgent,
        },
        AgentControlStoreError::StopReasonConflict,
        AgentControlStoreError::Conflict,
        AgentControlStoreError::RestartEvidenceRequired,
        AgentControlStoreError::RestartTurnUnsettled,
        AgentControlStoreError::WorktreeRecoveryConflict,
        AgentControlStoreError::LimitReached { limit: 2, live: 2 },
    ] {
        assert_eq!(child_control_error(error), SandboxStoreError::Conflict);
    }
}

fn retained_home_identity(parent: &Sandbox) -> Result<String, SandboxStoreError> {
    let identity = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .map(|attachment| attachment.identity());
    removal_home_identity(identity).map_err(|error| match error {
        RemovalHomeError::NotReady => SandboxStoreError::SandboxNotReady,
        RemovalHomeError::Corrupt(error) => SandboxStoreError::Corrupt(error.to_string()),
    })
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

// formal: no decision — Pass the actual Workspace::transition and append_sandbox_event results to
// cma_operation_runner::fenced_timeout::create_workspace_memory_finish::memory_terminal_write.
// Execute its event and row writes under the original lock.
// Witnesses: sandbox::store::memory::workspace_lifecycle::renewal_tests::memory_terminal_frame_appends_before_installing_the_row,
// sandbox::store::memory::workspace_lifecycle::renewal_tests::workspace_removal_first_memory_pin_requires_a_live_deadline.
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
