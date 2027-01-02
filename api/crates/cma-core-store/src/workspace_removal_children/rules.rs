//! Decide lineage and finality over the exact Workspace removal victims.

use cma_operation_runner::removal::{removal_child_belongs, RemovalChildScope};

use cma_operation_runner::removal::{removal_victims_match, RemovalVictims};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored identity, Worktree and status of one Agent in the removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct VictimAgent<'a> {
    pub id: &'a str,
    pub worktree: &'a str,
    pub status: &'a str,
}

/// The stored identity, Agent backlink and status of one Worktree in the removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct VictimWorktree<'a> {
    pub id: &'a str,
    pub agent: Option<&'a str>,
    pub status: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VictimAgentAdmission {
    InconsistentLineage,
    RequireSettledDelete,
    Live,
}

// Rule — An Agent and a Worktree form a pair only when each names the other.
#[cfg_attr(verus_keep_ghost, verus_spec(paired => ensures victim_pair_rule(agent, worktree, paired)))]
pub fn victims_name_each_other(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>) -> bool {
    agent.worktree == worktree.id && matches!(worktree.agent, Some(id) if id == agent.id)
}

// Rule — A Deleted Agent needs settled Delete evidence. Every other Agent needs its own paired Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures victim_admission_rule(agent, worktree, admission)))]
pub fn victim_agent_admission(
    agent: VictimAgent<'_>,
    worktree: Option<VictimWorktree<'_>>,
) -> VictimAgentAdmission {
    if agent.status == "deleted" {
        return VictimAgentAdmission::RequireSettledDelete;
    }
    match worktree {
        Some(worktree) if victims_name_each_other(agent, worktree) => VictimAgentAdmission::Live,
        _ => VictimAgentAdmission::InconsistentLineage,
    }
}

/// What becomes of one stored Agent of a Workspace removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VictimVerdict {
    Foreign,
    Unsettled,
    Accepted,
}

// Rule — An Agent outside the scope or without its pair is foreign. A Deleted one is accepted only with its settled Delete, which is read last.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict =>
    requires victim_settlement_answers(belongs, admission, settled),
    ensures victim_verdict_rule(belongs, admission, settled, verdict),
))]
pub fn victim_verdict<F: FnOnce() -> bool>(
    belongs: bool,
    admission: VictimAgentAdmission,
    settled: F,
) -> VictimVerdict {
    if !belongs || matches!(admission, VictimAgentAdmission::InconsistentLineage) {
        return VictimVerdict::Foreign;
    }
    if matches!(admission, VictimAgentAdmission::RequireSettledDelete) && !settled() {
        return VictimVerdict::Unsettled;
    }
    VictimVerdict::Accepted
}

// Rule — Qualify the actual Agent scope and linked Worktree before calling
// the original child's Delete reader. A foreign or live row never asks it.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict =>
    requires victim_observation_answers(workspace, scope, agent, worktree, settled),
    ensures victim_observation_result(workspace, scope, agent, worktree, settled, verdict),
))]
pub fn parse_victim_agent<F: FnOnce() -> bool>(
    workspace: RemovalChildScope<'_>,
    scope: RemovalChildScope<'_>,
    agent: VictimAgent<'_>,
    worktree: Option<VictimWorktree<'_>>,
    settled: F,
) -> VictimVerdict {
    victim_verdict(
        removal_child_belongs(workspace, scope),
        victim_agent_admission(agent, worktree),
        settled,
    )
}

// Rule — Every Agent that a Worktree names must be among the victims and name that Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures victim_backlinks_rule(agents@, worktrees@, complete)))]
pub fn victim_backlinks_complete(
    agents: &[VictimAgent<'_>],
    worktrees: &[VictimWorktree<'_>],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= worktrees.len(), forall|i: int| 0 <= i < index ==> backlink_present(agents@, #[trigger] worktrees@[i]), decreases worktrees.len() - index))]
    while index < worktrees.len() {
        let worktree = worktrees[index];
        let mut present = worktree.agent.is_none();
        let mut position = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant position <= agents.len(), present ==> backlink_present(agents@, worktree), !present ==> worktree.agent is Some && forall|j: int| 0 <= j < position ==> !names_each_other(#[trigger] agents@[j], worktree), decreases agents.len() - position))]
        while !present && position < agents.len() {
            present = victims_name_each_other(agents[position], worktree);
            position += 1;
        }
        if !present {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The removal is final only when every Agent is Deleted and every Worktree is Removed.
#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures victims_terminal_rule(agents@, worktrees@, terminal)))]
pub fn victims_are_terminal(agents: &[VictimAgent<'_>], worktrees: &[VictimWorktree<'_>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= agents.len(), forall|i: int| 0 <= i < index ==> (#[trigger] agents@[i]).status@ == "deleted"@, decreases agents.len() - index))]
    while index < agents.len() {
        if agents[index].status != "deleted" {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= worktrees.len(), forall|i: int| 0 <= i < index ==> (#[trigger] worktrees@[i]).status@ == "removed"@, decreases worktrees.len() - index))]
    while index < worktrees.len() {
        if worktrees[index].status != "removed" {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The original Paused snapshot skips controls only when it has no
// Agents and every Worktree is terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(reuse => ensures paused_removal_reuses_victims_result(agents@, worktrees@, reuse)))]
pub fn paused_removal_reuses_victims(
    agents: &[VictimAgent<'_>],
    worktrees: &[VictimWorktree<'_>],
) -> bool {
    agents.is_empty() && victims_are_terminal(agents, worktrees)
}

// Rule — After Paused child controls, both complete ordered ID lists must
// still be present and every current victim row must be terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures paused_removal_reread_result(&admitted, agents@, worktrees@, ready)))]
pub fn paused_removal_reread(
    admitted: RemovalVictims<'_>,
    agents: &[VictimAgent<'_>],
    worktrees: &[VictimWorktree<'_>],
) -> bool {
    let mut observed_agents = Vec::with_capacity(agents.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents.len(), observed_agents@.len() == index,
        forall |i: int| 0 <= i < index ==> #[trigger] observed_agents@[i] == agents@[i].id,
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        observed_agents.push(agents[index].id);
        index += 1;
    }
    let mut observed_worktrees = Vec::with_capacity(worktrees.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= worktrees.len(), observed_worktrees@.len() == index,
        forall |i: int| 0 <= i < index ==> #[trigger] observed_worktrees@[i] == worktrees@[i].id,
        decreases worktrees.len() - index,
    ))]
    while index < worktrees.len() {
        observed_worktrees.push(worktrees[index].id);
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(observed_agents@ =~= agents@.map_values(|row: VictimAgent| row.id));
        assert(observed_worktrees@ =~= worktrees@.map_values(|row: VictimWorktree| row.id));
    }
    let observed = RemovalVictims {
        agents: &observed_agents,
        worktrees: &observed_worktrees,
    };
    removal_victims_match(admitted, observed) && victims_are_terminal(agents, worktrees)
}

// Rule — A paused parent can settle only Worktrees that are Removed or paired with an Agent whose Delete can still run.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures victims_offline_rule(agents@, worktrees@, settles)))]
pub fn victims_can_settle_offline(
    agents: &[VictimAgent<'_>],
    worktrees: &[VictimWorktree<'_>],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= worktrees.len(), forall|i: int| 0 <= i < index ==> settles_offline(agents@, #[trigger] worktrees@[i]), decreases worktrees.len() - index))]
    while index < worktrees.len() {
        let worktree = worktrees[index];
        let mut settles = worktree.status == "removed";
        let mut position = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant position <= agents.len(), settles ==> settles_offline(agents@, worktree), !settles ==> worktree.status@ != "removed"@ && forall|j: int| 0 <= j < position ==> !live_pair(#[trigger] agents@[j], worktree), decreases agents.len() - position))]
        while !settles && position < agents.len() {
            let agent = agents[position];
            settles = agent.status != "deleted" && victims_name_each_other(agent, worktree);
            position += 1;
        }
        if !settles {
            return false;
        }
        index += 1;
    }
    true
}

/// A field of a stored child that its lock compares with the child that was read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VictimField {
    Id,
    Owner,
    Sandbox,
    Workspace,
    Status,
    Revision,
}

// Rule — A child is locked only as it was read: the same row of this Workspace, at the same status and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures victim_lock_rule(fields)))]
pub fn victim_lock_fields() -> [VictimField; 6] {
    [
        VictimField::Id,
        VictimField::Owner,
        VictimField::Sandbox,
        VictimField::Workspace,
        VictimField::Status,
        VictimField::Revision,
    ]
}
