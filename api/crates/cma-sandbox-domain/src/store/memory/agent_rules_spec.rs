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

pub open spec fn sandbox_agent_row_rule(
    sandbox: &str, parent: &str, key: &str, identity: &str, result: Result<bool, &'static str>,
) -> bool {
    let belongs = sandbox@ == parent@;
    let consistent = key@ == identity@;
    &&& (result == Ok(false) <==> !belongs)
    &&& (result == Ok(true) <==> belongs && consistent)
    &&& (result is Err <==> belongs && !consistent)
    &&& result is Err ==> result->Err_0@ == "stored Agent key disagrees with its identity"@
}

}
