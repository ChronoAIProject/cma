verus! {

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
