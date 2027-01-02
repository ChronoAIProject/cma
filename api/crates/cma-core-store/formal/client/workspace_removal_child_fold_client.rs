use cma_core_store::workspace_removal_children::{
    fold::{
        fold_removal_child_rows, ChildRows as Observation, ChildRowsAction as Action,
        ScopedRemovalTree,
    },
    rules::{VictimAgent, VictimVerdict, VictimWorktree},
};
use cma_operation_runner::removal::RemovalChildScope;
use vstd::prelude::*;

verus! {

pub fn check_removal_child_rows(
    workspace: RemovalChildScope<'_>,
    original: u64,
    later: u64,
    decoded: u64,
    tree: ScopedRemovalTree<u64>,
    foreign: ScopedRemovalTree<u64>,
    first_error: u64,
)
    requires
        original != later,
        tree.workspace.0@ == workspace.workspace_id@,
        tree.sandbox.0@ == workspace.sandbox_id@,
        tree.owner.0@ == workspace.owner@,
        foreign.workspace.0@ == workspace.workspace_id@,
        foreign.sandbox.0@ == workspace.sandbox_id@,
        foreign.owner.0@ != workspace.owner@,
{
    let ghost original_tree = tree.tree;
    let first = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::WorktreeRow(Some(original)));
    let inserted = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Worktree(Ok(tree)));
    let foreign_tree = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Worktree(Ok(foreign)));
    let bad_tree = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Worktree(Err(first_error)));
    let tree_end = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::WorktreeRow(None));
    let agent_row = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::AgentRow(Some(later)));
    let decoded_row = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Agent(Ok(decoded), later));
    let bad_agent = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Agent(Err(first_error), later));
    let appended = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Admission(decoded, VictimVerdict::Accepted));
    let foreign_agent = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Admission(decoded, VictimVerdict::Foreign));
    let unsettled = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Admission(decoded, VictimVerdict::Unsettled));
    let agent_end = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::AgentRow(None));
    let trees: [VictimWorktree<'_>; 1] = [VictimWorktree { id: "work", agent: Some("agent"), status: "ready" }];
    let both: [VictimAgent<'_>; 1] = [VictimAgent { id: "agent", worktree: "work", status: "ready" }];
    let absent: [VictimAgent<'_>; 0] = [];
    let linked = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Backlinks(&both, &trees));
    let missing = fold_removal_child_rows::<u64, u64, u64, u64>(workspace, Observation::Backlinks(&absent, &trees));
    let ghost expected =
        first == Action::DecodeWorktree(original) && inserted == Action::InsertWorktree(original_tree)
        && (foreign_tree is ForeignWorktree) && bad_tree == Action::DecodeFailed(first_error)
        && (tree_end is ReadAgent) && agent_row == Action::DecodeAgent(later)
        && decoded_row == Action::QualifyAgent(decoded, later) && bad_agent == Action::DecodeFailed(first_error)
        && appended == Action::AppendAgent(decoded) && (foreign_agent is ForeignAgent)
        && (unsettled is Conflict) && (agent_end is CheckBacklinks)
        && (linked is Complete) && (missing is Conflict);
    assert(expected); // checks removal_child_rows_result with workspace_removal_child_fold_client::check_removal_child_rows in workspace_removal_children::removal_children_keep_the_original_refusals_and_order
}

}
