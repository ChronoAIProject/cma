use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn names_each_other(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>) -> bool {
    worktree.agent matches Some(named) && (named@, worktree.id@) == (agent.id@, agent.worktree@)
}

pub open spec fn live_pair(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>) -> bool {
    agent.status@ != "deleted"@ && names_each_other(agent, worktree)
}

pub open spec fn backlink_present(agents: Seq<VictimAgent<'_>>, worktree: VictimWorktree<'_>) -> bool {
    worktree.agent is None || exists|j: int| 0 <= j < agents.len() && names_each_other(#[trigger] agents[j], worktree)
}

pub open spec fn settles_offline(agents: Seq<VictimAgent<'_>>, worktree: VictimWorktree<'_>) -> bool {
    worktree.status@ == "removed"@ || exists|j: int| 0 <= j < agents.len() && live_pair(#[trigger] agents[j], worktree)
}

pub open spec fn victim_pair_rule(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>, paired: bool) -> bool {
    paired <==> names_each_other(agent, worktree)
}

pub open spec fn victim_admission_rule(agent: VictimAgent<'_>, worktree: Option<VictimWorktree<'_>>, admission: VictimAgentAdmission) -> bool {
    &&& (admission is RequireSettledDelete <==> agent.status@ == "deleted"@)
    &&& (admission is Live <==> (worktree matches Some(tree) && live_pair(agent, tree)))
}

pub open spec fn victim_backlinks_rule(agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, complete: bool) -> bool {
    complete <==> forall|i: int| 0 <= i < worktrees.len() ==> backlink_present(agents, #[trigger] worktrees[i])
}

pub open spec fn victims_terminal_rule(agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, terminal: bool) -> bool {
    terminal <==> {
        &&& forall|i: int| 0 <= i < agents.len() ==> (#[trigger] agents[i]).status@ == "deleted"@
        &&& forall|i: int| 0 <= i < worktrees.len() ==> (#[trigger] worktrees[i]).status@ == "removed"@
    }
}

pub open spec fn victims_offline_rule(agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, settles: bool) -> bool {
    settles <==> forall|i: int| 0 <= i < worktrees.len() ==> settles_offline(agents, #[trigger] worktrees[i])
}

/// What the query with these fields answers for a stored child.
pub open spec fn victim_selected(
    fields: [VictimField; 6], row: spec_fn(VictimField) -> StoredCell, observed: spec_fn(VictimField) -> int,
) -> bool {
    &&& cell_matches(row(fields@[0]), observed(fields@[0]))
    &&& cell_matches(row(fields@[1]), observed(fields@[1]))
    &&& cell_matches(row(fields@[2]), observed(fields@[2]))
    &&& cell_matches(row(fields@[3]), observed(fields@[3]))
    &&& cell_matches(row(fields@[4]), observed(fields@[4]))
    &&& cell_matches(row(fields@[5]), observed(fields@[5]))
}

/// Exactly the stored children that agree with the observed one in all six fields.
pub open spec fn victim_lock_rule(fields: [VictimField; 6]) -> bool {
    forall |row: spec_fn(VictimField) -> StoredCell, observed: spec_fn(VictimField) -> int|
        #[trigger] victim_selected(fields, row, observed) <==> {
            &&& cell_matches(row(VictimField::Id), observed(VictimField::Id))
            &&& cell_matches(row(VictimField::Owner), observed(VictimField::Owner))
            &&& cell_matches(row(VictimField::Sandbox), observed(VictimField::Sandbox))
            &&& cell_matches(row(VictimField::Workspace), observed(VictimField::Workspace))
            &&& cell_matches(row(VictimField::Status), observed(VictimField::Status))
            &&& cell_matches(row(VictimField::Revision), observed(VictimField::Revision))
        }
}

/// The Delete of an Agent is asked only for a Deleted Agent in the scope. It then has one answer.
#[verifier::prophetic]
pub open spec fn victim_settlement_answers<F: FnOnce() -> bool>(
    belongs: bool, admission: VictimAgentAdmission, settled: F,
) -> bool {
    belongs && admission is RequireSettledDelete ==> crate::rules::answers_one_result(settled)
}

/// The scope comparison of the Runner says that this child belongs to the Workspace.
pub open spec fn victim_in_scope(workspace: RemovalChildScope<'_>, scope: RemovalChildScope<'_>) -> bool {
    exists |belongs: bool| #[trigger] cma_operation_runner::removal::child_scope_result(workspace, scope, belongs) && belongs
}

/// The Delete reader can answer that the Delete is settled.
#[verifier::prophetic]
pub open spec fn settled_yes<F: FnOnce() -> bool>(settled: F) -> bool {
    exists |answer: bool| #[trigger] settled.ensures((), answer) && answer
}

/// The Delete reader can answer that the Delete is not settled.
#[verifier::prophetic]
pub open spec fn settled_no<F: FnOnce() -> bool>(settled: F) -> bool {
    exists |answer: bool| #[trigger] settled.ensures((), answer) && !answer
}

#[verifier::prophetic]
pub open spec fn victim_verdict_rule<F: FnOnce() -> bool>(
    belongs: bool, admission: VictimAgentAdmission, settled: F, verdict: VictimVerdict,
) -> bool {
    &&& (verdict is Foreign <==> !belongs || admission is InconsistentLineage)
    &&& (verdict is Unsettled ==> admission is RequireSettledDelete && settled_no(settled))
    &&& (verdict is Accepted && admission is RequireSettledDelete ==> settled_yes(settled))
}

#[verifier::prophetic]
pub open spec fn victim_observation_answers<F: FnOnce() -> bool>(
    workspace: RemovalChildScope<'_>, scope: RemovalChildScope<'_>, agent: VictimAgent<'_>,
    worktree: Option<VictimWorktree<'_>>, settled: F,
) -> bool {
    let belongs = victim_in_scope(workspace, scope);
    belongs && agent.status@ == "deleted"@ ==> crate::rules::answers_one_result(settled)
}

#[verifier::prophetic]
pub open spec fn victim_observation_result<F: FnOnce() -> bool>(
    workspace: RemovalChildScope<'_>, scope: RemovalChildScope<'_>, agent: VictimAgent<'_>,
    worktree: Option<VictimWorktree<'_>>, settled: F, result: VictimVerdict,
) -> bool {
    let belongs = victim_in_scope(workspace, scope);
    let deleted = agent.status@ == "deleted"@;
    let paired = worktree matches Some(tree) && names_each_other(agent, tree);
    let foreign = !belongs || (!deleted && !paired);
    &&& (result is Foreign <==> foreign)
    &&& (result is Unsettled ==> deleted && settled_no(settled))
    &&& (result is Accepted && deleted ==> settled_yes(settled))
}

pub open spec fn paused_removal_reuses_victims_result(
    agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, reuse: bool,
) -> bool {
    reuse <==> agents.len() == 0
        && (forall |index: int| 0 <= index < worktrees.len() ==> (#[trigger] worktrees[index]).status@ == "removed"@)
}

pub open spec fn paused_removal_reread_result(
    admitted: &RemovalVictims<'_>,
    agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, ready: bool,
) -> bool {
    ready <==> cma_operation_runner::removal::same_victim_ids(admitted.agents@, agents.map_values(|row: VictimAgent| row.id))
        && cma_operation_runner::removal::same_victim_ids(admitted.worktrees@, worktrees.map_values(|row: VictimWorktree| row.id))
        && (forall |index: int| 0 <= index < agents.len() ==> (#[trigger] agents[index]).status@ == "deleted"@)
        && (forall |index: int| 0 <= index < worktrees.len() ==> (#[trigger] worktrees[index]).status@ == "removed"@)
}

}
