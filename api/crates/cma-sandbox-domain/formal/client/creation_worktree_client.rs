use cma_sandbox_domain::worktree_recovery_records::{
    creation_worktree_from_recoveries, AgentWorktreeRecovery,
};
use cma_types::WorktreeId;
use vstd::prelude::*;

verus! {

pub fn check_creation_worktree(
    mut earliest: AgentWorktreeRecovery,
    mut later: AgentWorktreeRecovery,
) {
    let current = WorktreeId("current".to_owned());
    let absent: &[AgentWorktreeRecovery] = &[];
    let initial = creation_worktree_from_recoveries(&current, absent);
    assert(initial.0@ == "current"@);

    earliest.original_worktree.id = WorktreeId("first".to_owned());
    later.original_worktree.id = WorktreeId("later".to_owned());
    let attempts = vec![earliest, later];
    let original = creation_worktree_from_recoveries(&current, &attempts);
    assert(original.0@ == "first"@); // checks creation_worktree_rule with creation_worktree_client::check_creation_worktree in worktree::creation_worktree_keeps_the_first_retained_original
}

}
