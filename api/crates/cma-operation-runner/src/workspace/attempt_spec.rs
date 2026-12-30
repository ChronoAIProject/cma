verus! {

pub open spec fn initialization_request_result(
    status: WorkspaceStatus, kind: MajorOpKind, admitted: bool,
) -> bool {
    admitted <==> status is Preparing && kind is CreateWorkspace
}

pub open spec fn setup_limit_result(requested: u64, budget: int, limit: u64) -> bool {
    &&& limit <= requested
    &&& limit as int <= budget
    &&& (limit == requested || limit as int == budget)
}

pub open spec fn setup_timeouts_result(
    kind: MajorOpKind, command: u64, total: u64, timeouts: SetupTimeouts,
) -> bool {
    let budget = cma_sandbox_domain::lease::budget_seconds_for_kind(kind);
    setup_limit_result(command, budget, timeouts.command_seconds)
        && setup_limit_result(total, budget, timeouts.total_seconds)
}

}
