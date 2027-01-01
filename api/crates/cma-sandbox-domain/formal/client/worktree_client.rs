use cma_sandbox_domain::{SandboxModelError, status::WorktreeStatus};
use cma_sandbox_domain::worktree::{abandoned_removal_status, worktree_status_revision};
use vstd::prelude::*;

verus! {

pub fn check_worktree_revision(revision: u64) {
    let next = worktree_status_revision(revision);
    assert((next is Ok) == (revision < u64::MAX)); // checks worktree_status_revision_rule with worktree_client::check_worktree_revision in worktree::worktree_removal_checks_status_then_advances_one_revision
    assert(next is Ok ==> next->Ok_0 as int == revision as int + 1);
    let last = worktree_status_revision(u64::MAX - 1);
    assert(last == Ok(u64::MAX));
    let overflow = worktree_status_revision(u64::MAX);
    assert(overflow == Err(SandboxModelError::InvalidValue { field: "worktree.revision" }));
}

pub fn check_abandoned_removal(status: WorktreeStatus, has_agent: bool) {
    let result = abandoned_removal_status(status, has_agent);
    assert((result is Ok) == (status is Creating && has_agent)); // checks worktree_removal_status_rule with worktree_client::check_abandoned_removal in worktree::worktree_removal_checks_status_then_advances_one_revision
    assert(result is Ok ==> result->Ok_0 is Removing);
    let orphan = abandoned_removal_status(WorktreeStatus::Creating, false);
    assert(orphan == Err(SandboxModelError::InvalidValue { field: "worktree" }));
    let unfinished = abandoned_removal_status(WorktreeStatus::Creating, true);
    assert(unfinished == Ok(WorktreeStatus::Removing));
}

} // verus!
