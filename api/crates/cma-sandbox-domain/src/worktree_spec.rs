use crate::status::{transition_refusal, worktree_edge, worktree_label};

verus! {

pub open spec fn worktree_update_rule(
    before: &Worktree, after: &Worktree, status: WorktreeStatus, result: Result<(), SandboxModelError>,
) -> bool {
    match result {
        Ok(()) => before.revision < u64::MAX
            && *after == (Worktree { status, revision: (before.revision + 1) as u64, ..*before }),
        Err(SandboxModelError::InvalidValue { field }) =>
            before.revision == u64::MAX && field@ == "worktree.revision"@ && *after == *before,
        _ => false,
    }
}

pub open spec fn worktree_step_rule(
    before: &Worktree, after: &Worktree, next: WorktreeStatus, result: Result<(), SandboxModelError>,
) -> bool {
    if worktree_edge(before.status, next) {
        worktree_update_rule(before, after, next, result)
    } else {
        *after == *before && result is Err
            && transition_refusal(result->Err_0, "worktree", worktree_label(before.status), worktree_label(next))
    }
}

pub open spec fn worktree_abandon_rule(
    before: &Worktree, after: &Worktree, result: Result<(), SandboxModelError>,
) -> bool {
    if before.status is Creating && before.agent_id is Some {
        worktree_update_rule(before, after, WorktreeStatus::Removing, result)
    } else {
        *after == *before && match result {
            Err(SandboxModelError::InvalidValue { field }) => field@ == "worktree"@,
            _ => false,
        }
    }
}

pub open spec fn worktree_status_revision_rule(
    revision: u64,
    result: Result<u64, SandboxModelError>,
) -> bool {
    match result {
        Ok(next) => revision < u64::MAX && next == revision + 1,
        Err(SandboxModelError::InvalidValue { field }) =>
            revision == u64::MAX && field@ == "worktree.revision"@,
        _ => false,
    }
}

pub open spec fn worktree_removal_status_rule(
    status: WorktreeStatus,
    has_agent: bool,
    result: Result<WorktreeStatus, SandboxModelError>,
) -> bool {
    match result {
        Ok(next) => status is Creating && has_agent && next is Removing,
        Err(SandboxModelError::InvalidValue { field }) =>
            (!(status is Creating) || !has_agent) && field@ == "worktree"@,
        _ => false,
    }
}

} // verus!
