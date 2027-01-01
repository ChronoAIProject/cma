verus! {

pub open spec fn workspace_operation_kind_rule(
    status: WorkspaceStatus, result: Option<MajorOpKind>,
) -> bool {
    result == if status is Preparing {
        Some(MajorOpKind::CreateWorkspace)
    } else if status is Removing {
        Some(MajorOpKind::RemoveWorkspace)
    } else {
        None
    }
}

pub open spec fn workspace_pending_operation_rule(status: WorkspaceStatus, result: bool) -> bool {
    result <==> status is Preparing || status is Removing
}

pub open spec fn workspace_work_settled_rule<Lease>(
    status: WorkspaceStatus, lease: Option<&Lease>, result: bool,
) -> bool {
    result <==> lease is None && !(status is Preparing || status is Removing)
}

pub open spec fn workspace_initial_preparation_rule<Recovery>(
    status: WorkspaceStatus, commit: Option<&str>, recovery: Option<&Recovery>, result: bool,
) -> bool {
    result <==> status is Preparing && commit is None && recovery is None
}

pub open spec fn workspace_unclaimed_prepare_rule<Recovery, Lease>(
    status: WorkspaceStatus, commit: Option<&str>, recovery: Option<&Recovery>,
    lease: Option<&Lease>, next_fence: u64, attempts: u32, result: bool,
) -> bool {
    result <==> status is Preparing && commit is None && recovery is None
        && lease is None && next_fence == 1 && attempts == 0
}

}
