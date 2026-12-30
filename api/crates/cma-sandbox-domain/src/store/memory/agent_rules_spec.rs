verus! {

pub open spec fn fresh_agent_rule(
    resolved: bool, installations: usize, recoveries: usize, result: Result<(), SandboxStoreError>,
) -> bool {
    let initial = !resolved && installations == 0 && recoveries == 0;
    result == if initial { Ok(()) } else { Err(SandboxStoreError::Conflict) }
}

pub open spec fn agent_worktree_rule(stored: &str, requested: &str, status: AgentStatus, result: bool) -> bool {
    result == (stored@ == requested@ && !(status is Deleted))
}

pub open spec fn agent_owner_rule(stored: &str, requested: &str, result: bool) -> bool {
    result == (stored@ == requested@)
}

}
