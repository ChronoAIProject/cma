verus! {

pub open spec fn workspace_terminal_plan_result(
    status: WorkspaceStatus, kind: MajorOpKind, phase: OpExecPhase,
    receipt: WorkspaceReceiptKind, result: Option<WorkspaceTerminalPlan>,
) -> bool {
    let initialization = status is Preparing && kind is CreateWorkspace;
    let removal = status is Removing && kind is RemoveWorkspace;
    &&& (result is Some <==> (initialization && !(receipt is Removed)) || (removal && receipt is Removed))
    &&& (result matches Some(plan) ==> {
        &&& plan.from == status
        &&& (receipt is Ready ==> plan.terminal is Ready)
        &&& (receipt is Discarded ==> plan.terminal is Failed)
        &&& (receipt is Removed ==> plan.terminal is Removed)
        &&& (plan.operation_name@ == if initialization { "create_workspace"@ } else { "remove_workspace"@ })
        &&& (plan.requires_live_execution <==> receipt is Ready || (receipt is Removed && phase is Executing))
    })
}

pub open spec fn workspace_publication_window_result(
    phase: OpExecPhase, now_ms: i64, deadline_ms: i64, result: bool,
) -> bool {
    result <==> phase is Executing && now_ms < deadline_ms
}

pub open spec fn workspace_publication_identity_result(
    claimed: WorkspacePublicationIdentity<'_>, observed: WorkspacePublicationIdentity<'_>, result: bool,
) -> bool {
    let same_frame =
        (claimed.workspace_id@, claimed.sandbox_id@, claimed.owner@, claimed.name@, claimed.path@, claimed.revision)
            == (observed.workspace_id@, observed.sandbox_id@, observed.owner@, observed.name@, observed.path@, observed.revision);
    result <==> same_frame
}

pub open spec fn workspace_readback_lease_result(
    terminal: WorkspaceStatus, result: WorkspaceReadbackLease,
) -> bool {
    result is DiscardedInitialization <==> terminal is Failed
}

}
