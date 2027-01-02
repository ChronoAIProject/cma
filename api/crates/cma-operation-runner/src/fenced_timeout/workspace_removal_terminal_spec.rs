verus! {

#[verifier::prophetic]
pub open spec fn settled_agent_prefix<'a, A, F: Fn(&'a A) -> bool>(
    agents: &'a [A], settled: F, end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==>
        #[trigger] settled.ensures((&agents@[index],), true)
}

#[verifier::prophetic]
pub open spec fn removed_worktree_prefix<'a, W, S: Fn(&'a W) -> WorktreeStatus>(
    worktrees: &'a [W], status: S, end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==>
        #[trigger] status.ensures((&worktrees@[index],), WorktreeStatus::Removed)
}

#[verifier::prophetic]
pub open spec fn workspace_terminal_answers<'a, A, W, F, S>(
    agents: &'a [A], worktrees: &'a [W], settled: F, status: S,
) -> bool
where F: Fn(&'a A) -> bool, S: Fn(&'a W) -> WorktreeStatus
{
    &&& forall |index: int| 0 <= index < agents.len()
        && settled_agent_prefix(agents, settled, index) ==> {
        &&& #[trigger] settled.requires((&agents@[index],))
        &&& forall |first: bool, second: bool|
            #[trigger] settled.ensures((&agents@[index],), first)
            && #[trigger] settled.ensures((&agents@[index],), second) ==> first == second
    }
    &&& (settled_agent_prefix(agents, settled, agents.len() as int) ==>
        forall |index: int| 0 <= index < worktrees.len()
            && removed_worktree_prefix(worktrees, status, index) ==> {
            &&& #[trigger] status.requires((&worktrees@[index],))
            &&& forall |first: WorktreeStatus, second: WorktreeStatus|
                #[trigger] status.ensures((&worktrees@[index],), first)
                && #[trigger] status.ensures((&worktrees@[index],), second) ==> first == second
        })
}

#[verifier::prophetic]
pub open spec fn workspace_terminal_result<'a, A, W, F, S>(
    agents: &'a [A], worktrees: &'a [W], settled: F, status: S, result: bool,
) -> bool
where F: Fn(&'a A) -> bool, S: Fn(&'a W) -> WorktreeStatus
{
    result <==> settled_agent_prefix(agents, settled, agents.len() as int)
        && removed_worktree_prefix(worktrees, status, worktrees.len() as int)
}

}

verus! {

use crate::removal::child_scope_result;
use cma_sandbox_domain::lease::lease_origin_rule;

pub open spec fn removal_agent_linked(
    workspace: RemovalChildScope<'_>, agent: ObservedRemovalAgent<'_>,
) -> bool {
    agent.worktree matches Some(link)
        && link.workspace@ == workspace.workspace_id@
        && (link.agent matches Some(id) && id@ == agent.id@)
}

pub open spec fn removal_worktree_linked(
    workspace: RemovalChildScope<'_>, tree: ObservedRemovalWorktree<'_>,
) -> bool {
    !tree.expects_agent || (tree.agent matches Some(link)
        && link.workspace@ == workspace.workspace_id@ && link.worktree@ == tree.id@)
}

pub open spec fn removal_agents_sound(
    workspace: RemovalChildScope<'_>, agents: &[ObservedRemovalAgent<'_>], end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==> {
        let agent = #[trigger] agents@[index];
        child_scope_result(workspace, agent.scope, true)
            && (agent.status is Deleted || removal_agent_linked(workspace, agent))
    }
}

pub open spec fn removal_worktrees_sound(
    workspace: RemovalChildScope<'_>, worktrees: &[ObservedRemovalWorktree<'_>], end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==>
        child_scope_result(workspace, (#[trigger] worktrees@[index]).scope, true)
}

pub open spec fn removal_roster_lengths(
    admitted: RemovalVictims<'_>, agents: &[ObservedRemovalAgent<'_>],
    worktrees: &[ObservedRemovalWorktree<'_>],
) -> bool {
    admitted.agents.len() == agents.len() && admitted.worktrees.len() == worktrees.len()
}

pub open spec fn removal_agent_prefix(
    workspace: RemovalChildScope<'_>, admitted: RemovalVictims<'_>,
    agents: &[ObservedRemovalAgent<'_>], end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==> {
        let agent = #[trigger] agents@[index];
        admitted.agents@[index]@ == agent.id@ && removal_agent_linked(workspace, agent)
    }
}

pub open spec fn removal_worktree_prefix(
    workspace: RemovalChildScope<'_>, admitted: RemovalVictims<'_>,
    worktrees: &[ObservedRemovalWorktree<'_>], end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==> {
        let tree = #[trigger] worktrees@[index];
        admitted.worktrees@[index]@ == tree.id@ && removal_worktree_linked(workspace, tree)
    }
}

pub open spec fn memory_removal_roster_result(
    workspace: RemovalChildScope<'_>, admitted: RemovalVictims<'_>,
    agents: &[ObservedRemovalAgent<'_>], worktrees: &[ObservedRemovalWorktree<'_>],
    result: MemoryRemovalRoster,
) -> bool {
    let sound = removal_agents_sound(workspace, agents, agents.len() as int)
        && removal_worktrees_sound(workspace, worktrees, worktrees.len() as int);
    let exact = removal_roster_lengths(admitted, agents, worktrees)
        && removal_agent_prefix(workspace, admitted, agents, agents.len() as int)
        && removal_worktree_prefix(workspace, admitted, worktrees, worktrees.len() as int);
    match result {
        MemoryRemovalRoster::Corrupt => !sound,
        MemoryRemovalRoster::Conflict => sound && !exact,
        MemoryRemovalRoster::Matched => sound && exact,
    }
}

pub open spec fn memory_removal_evidence_result(
    roster: MemoryRemovalRoster, evidence: Option<bool>, result: MemoryRemovalEvidence,
) -> bool {
    match result {
        MemoryRemovalEvidence::Corrupt => roster is Corrupt,
        MemoryRemovalEvidence::Conflict => roster is Conflict
            || (roster is Matched && (evidence matches Some(answer) && !answer)),
        MemoryRemovalEvidence::Read => roster is Matched && evidence is None,
        MemoryRemovalEvidence::Accepted => roster is Matched && (evidence matches Some(answer) && answer),
    }
}

pub open spec fn memory_removal_terminal_input_result(
    valid: bool, result: MemoryRemovalEvidence,
) -> bool {
    (result is Read && valid) || (result is Conflict && !valid)
}

pub open spec fn memory_removal_agent_evidence_result(
    status: AgentStatus, evidence: Option<bool>, result: MemoryRemovalEvidence,
) -> bool {
    if status is Deleted {
        memory_removal_evidence_result(MemoryRemovalRoster::Matched, evidence, result)
    } else {
        result is Accepted
    }
}

pub open spec fn offline_worktree_prefix(worktrees: &[MemoryOfflineWorktree], end: int) -> bool {
    forall |index: int| 0 <= index < end ==> {
        let tree = #[trigger] worktrees@[index];
        tree.status is Removed || (tree.linked_agent matches Some(status) && !(status is Deleted))
    }
}

pub open spec fn memory_offline_children_result(
    worktrees: &[MemoryOfflineWorktree], eligible: bool,
) -> bool {
    eligible == offline_worktree_prefix(worktrees, worktrees.len() as int)
}

pub open spec fn memory_retained_action_result(
    observed: MemoryRetainedObservation, result: MemoryRetainedAction,
) -> bool {
    match observed {
        MemoryRetainedObservation::Parent { status, stopped } => {
            let read = stopped && status is Paused;
            (result is ReadOfflineChildren && read) || (result is SkipOfflineChildren && !read)
        },
        MemoryRetainedObservation::Initial { terminal } =>
            (result is Recheck && terminal) || (result is ReadChildren && !terminal),
        MemoryRetainedObservation::Child(status) =>
            (result is SkipChild && status is Deleted) || (result is SettleChild && !(status is Deleted)),
        MemoryRetainedObservation::Rechecked(terminal) =>
            (result is Publish && terminal) || (result is Conflict && !terminal),
    }
}

pub open spec fn memory_removal_lease_result(
    valid: bool, lease: &ActiveOpLease, origin: u64, result: bool,
) -> bool {
    result == (valid && lease_origin_rule(lease, origin))
}

}
