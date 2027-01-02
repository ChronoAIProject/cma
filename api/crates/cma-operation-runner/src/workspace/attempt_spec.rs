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

pub open spec fn inspection_retry_result(class: &str, retryable: bool, result: bool) -> bool {
    !result <==> !retryable && class@ == "workspace_parent_retired"@
}

pub open spec fn initialization_target_action_result<Target, Reply, Refusal>(
    observed: Result<Target, Refusal>,
    result: Result<Target, InitializationAttempt<Reply, Refusal>>,
) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (observed is Ok ==> result->Ok_0 == observed->Ok_0)
    &&& (observed is Err ==> result == Err(InitializationAttempt::TargetRefused(observed->Err_0)))
}

pub open spec fn initialization_send_action_result<Reply, Refusal>(
    observed: Option<Reply>, result: InitializationAttempt<Reply, Refusal>,
) -> bool {
    &&& (result is FenceExpired <==> observed is None)
    &&& (result is Dispatched <==> observed is Some)
    &&& (observed is Some ==> result == InitializationAttempt::Dispatched(observed->Some_0))
}

pub open spec fn initialization_pin_budget_result<B,E>(observed: Result<Option<B>,E>, result: Result<InitializationPin<B>,E>) -> bool {
    match observed {
        Ok(Some(budget)) => result == Ok(InitializationPin::Proceed(budget)),
        Ok(None) => result == Ok(InitializationPin::FenceExpired),
        Err(error) => result == Err(error),
    }
}

}
