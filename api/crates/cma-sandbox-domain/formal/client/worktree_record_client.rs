use cma_sandbox_domain::status::*;
use cma_sandbox_domain::worktree::naming::*;
use cma_sandbox_domain::worktree::record::*;
use cma_sandbox_domain::worktree::*;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_worktree_path(path: &str, workspace: &str, name: &str, other: &str)
    requires
        path.spec_bytes() == SANDBOX_HOME.spec_bytes() + workspace.spec_bytes() + "/.worktrees/".spec_bytes() + name.spec_bytes(),
        other.spec_bytes() != path.spec_bytes(),
{
    let own = is_worktree_path(path, workspace, name);
    let foreign = is_worktree_path(other, workspace, name);
    let ghost exact = own && !foreign;
    assert(exact); // checks worktree_path_rule with worktree_record_client::check_worktree_path in worktree_record::a_worktree_lies_in_its_workspace
}

pub fn check_worktree_accepted(parent: WorktreeParent<'_>, tree: WorktreeForm<'_>, foreign: &str)
    requires
        worktree_lineage(parent, tree), parent.status is Ready, worktree_well_formed(parent.name, tree), foreign@ != tree.owner@,
{
    let whole = worktree_accepted(parent, tree);
    let busy = worktree_accepted(WorktreeParent { status: WorkspaceStatus::Removing, ..parent }, WorktreeForm { revision: 0, ..tree });
    let new = worktree_accepted(parent, WorktreeForm { revision: 0, ..tree });
    let stranger = worktree_accepted(WorktreeParent { status: WorkspaceStatus::Removing, ..parent }, WorktreeForm { owner: foreign, ..tree });
    let ghost exact = whole is Ok
        && busy == Err::<(), _>(SandboxModelError::Prerequisite { resource: "worktree", detail: "workspace is not ready" })
        && new == Err::<(), _>(SandboxModelError::InvalidValue { field: "worktree" })
        && stranger == Err::<(), _>(SandboxModelError::Prerequisite { resource: "worktree", detail: "workspace lineage does not match" });
    assert(exact); // checks worktree_accepted_rule with worktree_record_client::check_worktree_accepted in worktree_record::a_worktree_belongs_to_a_ready_workspace
}

pub fn check_worktree_step(tree: &mut Worktree, last: &mut Worktree)
    requires old(tree).status is Creating, old(tree).revision == 7, old(last).status is Creating, old(last).revision == u64::MAX,
{
    let ghost before = *tree;
    let ghost full = *last;
    let refused = tree.transition(WorktreeStatus::Removed);
    let ghost same = *tree == before && refused is Err;
    let ready = tree.transition(WorktreeStatus::Ready);
    let ended = last.transition(WorktreeStatus::Ready);
    let ghost exact = same && ready is Ok && *tree == (Worktree { status: WorktreeStatus::Ready, revision: 8, ..before })
        && ended is Err && *last == full;
    assert(exact); // checks worktree_step_rule with worktree_record_client::check_worktree_step in worktree_record::a_worktree_moves_one_step_with_one_revision
}

pub fn check_worktree_abandon(tree: &mut Worktree, other: &mut Worktree)
    requires
        old(tree).status is Creating, old(tree).revision == 7, old(tree).agent_id is Some,
        old(other).status is Creating, old(other).revision == 7, old(other).agent_id is None,
{
    let ghost before = *tree;
    let ghost kept = *other;
    let removed = tree.remove_abandoned_agent_worktree();
    let refused = other.remove_abandoned_agent_worktree();
    let ghost exact = removed is Ok && *tree == (Worktree { status: WorktreeStatus::Removing, revision: 8, ..before })
        && refused is Err && *other == kept;
    assert(exact); // checks worktree_abandon_rule with worktree_record_client::check_worktree_abandon in worktree_record::an_unfinished_agent_worktree_is_removed
}

} // verus!
