verus! {

pub open spec fn undispatched_lineage_rule(rows: UndispatchedRows<'_>, result: bool) -> bool {
    result == {
        &&& rows.agent_operation matches Some(agent) && rows.sandbox_operation matches Some(sandbox) && agent@ == sandbox@
        &&& rows.sandbox is Provisioning || rows.sandbox is Active
        &&& rows.profile_slot is Some && rows.profile_matches
        &&& rows.worktree is Creating || rows.worktree is Failed
        &&& rows.never_opened
    }
}

pub open spec fn workspace_admits_stop(workspace: WorkspaceStatus, local_claim: bool, undispatched: bool) -> bool {
    ||| workspace is Ready
    ||| workspace is Removing
    ||| workspace is Preparing && local_claim && undispatched
}

pub open spec fn lineage_stop_rule(workspace: WorkspaceStatus, local_claim: bool, undispatched: bool, result: bool) -> bool {
    result == workspace_admits_stop(workspace, local_claim, undispatched)
}

pub open spec fn lineage_guard_rule(purpose: FencePurpose, stopping: bool, workspace: WorkspaceStatus, undispatched: bool, result: Option<ParentGuard>) -> bool {
    let refused = stopping && !workspace_admits_stop(workspace, purpose is Claim, undispatched);
    match result {
        None => refused,
        Some(guard) => !refused && guard.names_status == stopping && guard.needs_active == (purpose is Restart),
    }
}

} // verus!
