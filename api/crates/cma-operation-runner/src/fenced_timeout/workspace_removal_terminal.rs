//! Complete terminal evidence for the two admitted Workspace victim lists.

use crate::removal::{removal_child_belongs, RemovalChildScope, RemovalVictims};
use cma_sandbox_domain::lease::ActiveOpLease;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorktreeStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_removal_terminal_spec.rs");

// Rule — Every admitted Agent must have its terminal Delete evidence before
// the first Worktree is read. Every admitted Worktree must still be Removed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires workspace_terminal_answers(agents, worktrees, settled, status),
    ensures workspace_terminal_result(agents, worktrees, settled, status, result),
))]
pub fn workspace_terminal_victims<'a, A, W, F, S>(
    agents: &'a [A],
    worktrees: &'a [W],
    settled: F,
    status: S,
) -> bool
where
    F: Fn(&'a A) -> bool,
    S: Fn(&'a W) -> WorktreeStatus,
{
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents.len(),
        workspace_terminal_answers(agents, worktrees, settled, status),
        settled_agent_prefix(agents, settled, index as int),
        decreases agents.len() - index
    ))]
    while index < agents.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(settled.requires((&agents@[index as int],)));
        }
        if !settled(&agents[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(settled.ensures((&agents@[index as int],), false));
                assert(!settled.ensures((&agents@[index as int],), true));
                assert(!settled_agent_prefix(agents, settled, agents.len() as int));
            }
            return false;
        }
        index += 1;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= worktrees.len(),
        workspace_terminal_answers(agents, worktrees, settled, status),
        settled_agent_prefix(agents, settled, agents.len() as int),
        removed_worktree_prefix(worktrees, status, index as int),
        decreases worktrees.len() - index
    ))]
    while index < worktrees.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(status.requires((&worktrees@[index as int],)));
        }
        let observed = status(&worktrees[index]);
        if !matches!(observed, WorktreeStatus::Removed) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(status.ensures((&worktrees@[index as int],), observed));
                assert(!status.ensures((&worktrees@[index as int],), WorktreeStatus::Removed));
                assert(!removed_worktree_prefix(worktrees, status, worktrees.len() as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Backlink read by the Agent's stored Worktree ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RemovalAgentLink<'a> {
    pub workspace: &'a str,
    pub agent: Option<&'a str>,
}

/// Backlink read by the Worktree's stored Agent ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RemovalWorktreeLink<'a> {
    pub workspace: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedRemovalAgent<'a> {
    pub id: &'a str,
    pub scope: RemovalChildScope<'a>,
    pub status: AgentStatus,
    pub worktree: Option<RemovalAgentLink<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedRemovalWorktree<'a> {
    pub id: &'a str,
    pub scope: RemovalChildScope<'a>,
    pub expects_agent: bool,
    pub agent: Option<RemovalWorktreeLink<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryRemovalRoster {
    Corrupt,
    Conflict,
    Matched,
}

// Rule — Foreign scope and a broken live Agent pair are corrupt before an
// ordinary roster mismatch. Every admitted ID and both backlinks must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_removal_roster_result(workspace, admitted, agents, worktrees, result),
))]
pub fn memory_removal_roster(
    workspace: RemovalChildScope<'_>,
    admitted: RemovalVictims<'_>,
    agents: &[ObservedRemovalAgent<'_>],
    worktrees: &[ObservedRemovalWorktree<'_>],
) -> MemoryRemovalRoster {
    let mut matched =
        admitted.agents.len() == agents.len() && admitted.worktrees.len() == worktrees.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= worktrees.len(),
        removal_worktrees_sound(workspace, worktrees, index as int),
        matched <==> removal_roster_lengths(admitted, agents, worktrees)
            && removal_worktree_prefix(workspace, admitted, worktrees, index as int),
        decreases worktrees.len() - index
    ))]
    while index < worktrees.len() {
        let tree = worktrees[index];
        if !removal_child_belongs(workspace, tree.scope) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!removal_worktrees_sound(workspace, worktrees, worktrees.len() as int));
            }
            return MemoryRemovalRoster::Corrupt;
        }
        let linked = !tree.expects_agent
            || matches!(tree.agent, Some(link)
            if link.workspace == workspace.workspace_id && link.worktree == tree.id);
        matched = matched && linked && admitted.worktrees[index] == tree.id;
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= agents.len(),
        removal_worktrees_sound(workspace, worktrees, worktrees.len() as int),
        removal_agents_sound(workspace, agents, index as int),
        matched <==> removal_roster_lengths(admitted, agents, worktrees)
            && removal_worktree_prefix(workspace, admitted, worktrees, worktrees.len() as int)
            && removal_agent_prefix(workspace, admitted, agents, index as int),
        decreases agents.len() - index
    ))]
    while index < agents.len() {
        let agent = agents[index];
        let linked = matches!(agent.worktree, Some(link)
            if link.workspace == workspace.workspace_id
                && matches!(link.agent, Some(id) if id == agent.id));
        if !removal_child_belongs(workspace, agent.scope)
            || (!matches!(agent.status, AgentStatus::Deleted) && !linked)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!removal_agents_sound(workspace, agents, agents.len() as int));
            }
            return MemoryRemovalRoster::Corrupt;
        }
        matched = matched && linked && admitted.agents[index] == agent.id;
        index += 1;
    }

    if matched {
        MemoryRemovalRoster::Matched
    } else {
        MemoryRemovalRoster::Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryRemovalEvidence {
    Corrupt,
    Conflict,
    Read,
    Accepted,
}

// Rule — A corrupt or mismatched roster never reads Delete evidence. A roster
// that agrees reaches evidence once and accepts only its complete true result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_removal_evidence_result(roster, evidence, result),
))]
pub fn memory_removal_evidence(
    roster: MemoryRemovalRoster,
    evidence: Option<bool>,
) -> MemoryRemovalEvidence {
    match roster {
        MemoryRemovalRoster::Corrupt => MemoryRemovalEvidence::Corrupt,
        MemoryRemovalRoster::Conflict => MemoryRemovalEvidence::Conflict,
        MemoryRemovalRoster::Matched => match evidence {
            None => MemoryRemovalEvidence::Read,
            Some(true) => MemoryRemovalEvidence::Accepted,
            Some(false) => MemoryRemovalEvidence::Conflict,
        },
    }
}

// Rule — Read full terminal evidence only after Deleted-subset validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_removal_terminal_input_result(valid, result),
))]
pub fn memory_removal_terminal_input(valid: bool) -> MemoryRemovalEvidence {
    if valid {
        MemoryRemovalEvidence::Read
    } else {
        MemoryRemovalEvidence::Conflict
    }
}

// Rule — A live Agent needs no terminal Delete observation during validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_removal_agent_evidence_result(status, evidence, result),
))]
pub fn memory_removal_agent_evidence(
    status: AgentStatus,
    evidence: Option<bool>,
) -> MemoryRemovalEvidence {
    if matches!(status, AgentStatus::Deleted) {
        memory_removal_evidence(MemoryRemovalRoster::Matched, evidence)
    } else {
        MemoryRemovalEvidence::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MemoryOfflineWorktree {
    pub status: WorktreeStatus,
    pub linked_agent: Option<AgentStatus>,
}

// Rule — Every offline Worktree is Removed or names a still-live Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures
    memory_offline_children_result(worktrees, eligible),
))]
pub fn memory_offline_children(worktrees: &[MemoryOfflineWorktree]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= worktrees.len(),
        offline_worktree_prefix(worktrees, index as int),
        decreases worktrees.len() - index
    ))]
    while index < worktrees.len() {
        let tree = worktrees[index];
        if !matches!(tree.status, WorktreeStatus::Removed)
            && !matches!(tree.linked_agent, Some(status) if !matches!(status, AgentStatus::Deleted))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!offline_worktree_prefix(worktrees, worktrees.len() as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MemoryRetainedObservation {
    Parent {
        status: SandboxStatus,
        stopped: bool,
    },
    Initial {
        terminal: bool,
    },
    Child(AgentStatus),
    Rechecked(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryRetainedAction {
    ReadOfflineChildren,
    SkipOfflineChildren,
    Recheck,
    ReadChildren,
    SkipChild,
    SettleChild,
    Publish,
    Conflict,
}

// Rule — Read offline eligibility only for a stopped Paused parent.
// Skip controls for a terminal roster, settle each remaining live
// child in order, and publish only after the complete final recheck.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_retained_action_result(observed, result),
))]
pub fn memory_retained_action(observed: MemoryRetainedObservation) -> MemoryRetainedAction {
    use MemoryRetainedAction as Action;
    match observed {
        MemoryRetainedObservation::Parent { status, stopped } => {
            if stopped && matches!(status, SandboxStatus::Paused) {
                Action::ReadOfflineChildren
            } else {
                Action::SkipOfflineChildren
            }
        }
        MemoryRetainedObservation::Initial { terminal } => {
            if terminal {
                Action::Recheck
            } else {
                Action::ReadChildren
            }
        }
        MemoryRetainedObservation::Child(status) => {
            if matches!(status, AgentStatus::Deleted) {
                Action::SkipChild
            } else {
                Action::SettleChild
            }
        }
        MemoryRetainedObservation::Rechecked(terminal) => {
            if terminal {
                Action::Publish
            } else {
                Action::Conflict
            }
        }
    }
}

// Rule — Keep the admitted removal operation and its original effect fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    memory_removal_lease_result(valid, lease, origin, result),
))]
pub fn memory_removal_lease(valid: bool, lease: &ActiveOpLease, origin: u64) -> bool {
    valid && lease.originating_fence() == origin
}
