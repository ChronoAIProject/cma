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

pub open spec fn workspace_publication_plan_result(
    status: WorkspaceStatus, kind: MajorOpKind, phase: OpExecPhase,
    receipt: WorkspaceReceiptKind, now_ms: i64, deadline_ms: i64,
    result: Option<WorkspaceTerminalPlan>,
) -> bool {
    let live = phase is Executing && now_ms < deadline_ms;
    let initialization = status is Preparing && kind is CreateWorkspace;
    let removal = status is Removing && kind is RemoveWorkspace;
    let may_publish = (initialization && (receipt is Discarded || (receipt is Ready && live)))
        || (removal && receipt is Removed && (phase is FencingRollback || live));
    &&& (result is Some <==> may_publish)
    &&& (result is Some ==> workspace_terminal_plan_result(status, kind, phase, receipt, result))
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

pub open spec fn workspace_parent_identity_result(
    sandbox_id: &str, owner: &str, parent_id: &str, parent_owner: &str, result: bool,
) -> bool {
    result <==> (sandbox_id@, owner@) == (parent_id@, parent_owner@)
}

pub open spec fn workspace_effect_parent_gate_result(
    credential_delivered: bool, capturing: bool, archive_pending: bool, result: bool,
) -> bool {
    !result <==> !credential_delivered || capturing || archive_pending
}

pub open spec fn workspace_parent_readback_result(
    expected: WorkspaceParentReadback<'_>, observed: WorkspaceParentReadback<'_>, result: bool,
) -> bool {
    let before = (expected.owner@, expected.status, expected.key_generation, expected.runtime_generation);
    let after = (observed.owner@, observed.status, observed.key_generation, observed.runtime_generation);
    result <==> before == after
}

pub open spec fn workspace_commit_plan_result<E>(
    acknowledgment: Result<(), WorkspaceCommitFailure<E>>, status: WorkspaceStatus,
    result: Result<WorkspaceCommitPlan<E>, E>,
) -> bool {
    &&& (result == Ok(WorkspaceCommitPlan::Published) <==> acknowledgment is Ok)
    &&& ((result matches Ok(WorkspaceCommitPlan::ReadBack { .. })) <==>
        (acknowledgment matches Err(WorkspaceCommitFailure::Uncertain(_))))
    &&& (result matches Ok(WorkspaceCommitPlan::ReadBack { error, lease }) ==>
        acknowledgment == Err(WorkspaceCommitFailure::Uncertain(error))
        && workspace_readback_lease_result(status, lease))
    &&& (result matches Err(error) ==>
        acknowledgment == Err(WorkspaceCommitFailure::Definitive(error)))
}

pub open spec fn workspace_effect_operation_result(
    status: WorkspaceStatus, kind: MajorOpKind, result: Option<&str>,
) -> bool {
    let create = status is Preparing && kind is CreateWorkspace;
    let remove = status is Removing && kind is RemoveWorkspace;
    &&& (result is Some <==> create || remove)
    &&& (result matches Some(name) ==> (create && name@ == "create_workspace"@)
        || (remove && name@ == "remove_workspace"@))
}

pub open spec fn workspace_rollback_due_result(
    phase: OpExecPhase, now_ms: i64, deadline_ms: i64, result: bool,
) -> bool {
    result <==> phase is Executing && deadline_ms <= now_ms
}

}
