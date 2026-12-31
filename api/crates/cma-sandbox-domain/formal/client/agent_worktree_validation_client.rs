use cma_sandbox_domain::sandbox::store::agent_worktree_validation::*;
use cma_sandbox_domain::worktree::Worktree;
use vstd::prelude::*;

verus! {

pub fn check_worktree_publication_delta(current: &Worktree, offered: &VersionedWorktree) {
    let result = validate_worktree_delta(current, Some(offered), PublicationKind::WorkspaceBound);
    assert(result is Ok ==> offered.worktree.branch@ == current.branch@); // checks worktree_publication_delta_rule with agent_worktree_validation_client::check_worktree_publication_delta in store_cases::worktree_publication_keeps_exact_identity_and_commit
    assert(result is Ok ==> current.base_commit@.len() == 0 && offered.expected_revision == current.revision);
    let result = validate_worktree_delta(current, None, PublicationKind::WorkspaceBound);
    assert(result is Err);
}

}
