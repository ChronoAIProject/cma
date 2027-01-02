use cma_operation_runner::workspace::attempt::{
    initialization_pin_budget, initialization_request_allowed, initialization_send_action, initialization_target_action, InitializationPin,
    inspection_retry, setup_timeouts, InitializationAttempt,
};

verus! {

pub fn check_initialization_request_admission() {
    let wrong_kind = initialization_request_allowed(WorkspaceStatus::Preparing, MajorOpKind::RemoveWorkspace);
    assert(!wrong_kind); // checks initialization_request_result with check_initialization_request_admission in workspace_attempt::initialization_request_keeps_the_admitted_kind_and_limits
    let finished = initialization_request_allowed(WorkspaceStatus::Ready, MajorOpKind::CreateWorkspace);
    assert(!finished);
    let admitted = initialization_request_allowed(WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace);
    assert(admitted);
}

pub fn check_setup_timeouts() {
    let clamped = setup_timeouts(MajorOpKind::CreateWorkspace, 19, 301);
    assert(clamped.command_seconds == 19 && clamped.total_seconds == 180); // checks setup_timeouts_result with check_setup_timeouts in workspace_attempt::initialization_request_keeps_the_admitted_kind_and_limits
    let reversed = setup_timeouts(MajorOpKind::CreateWorkspace, 301, 19);
    assert(reversed.command_seconds == 180 && reversed.total_seconds == 19);
}

pub fn check_inspection_retry() {
    let terminal = inspection_retry("workspace_parent_retired", false);
    assert(!terminal); // checks inspection_retry_result with check_inspection_retry in workspace_attempt::inspection_retry_requires_conclusive_retirement_to_stop
    let transient = inspection_retry("workspace_dependency_unavailable", false);
    assert(transient);
    let retryable = inspection_retry("workspace_parent_retired", true);
    assert(retryable);
}

pub fn check_initialization_target_action<Target, Refusal>(observed: Result<Target, Refusal>) {
    let result = initialization_target_action::<Target, (), Refusal>(observed);
    assert((observed is Err) ==> result == Err(InitializationAttempt::TargetRefused(observed->Err_0))); // checks initialization_target_action_result with check_initialization_target_action in workspace_attempt::initialization_keeps_the_effect_order_and_exact_second_budget
    assert((observed is Ok) ==> result == Ok(observed->Ok_0));
}

pub fn check_initialization_send_action<Reply>(observed: Option<Reply>) {
    let result = initialization_send_action::<Reply, ()>(observed);
    assert((observed is Some) ==> result == InitializationAttempt::Dispatched(observed->Some_0)); // checks initialization_send_action_result with check_initialization_send_action in workspace_attempt::initialization_keeps_the_effect_order_and_exact_second_budget
    assert((observed is None) ==> result is FenceExpired);
}

pub fn check_initialization_pin_budget() {
    let available = initialization_pin_budget::<u64,u64>(Ok(Some(7)));
    let expired = initialization_pin_budget::<u64,u64>(Ok(None));
    let invalid = initialization_pin_budget::<u64,u64>(Err(13));
    assert(available == Ok(InitializationPin::Proceed(7)) && expired == Ok(InitializationPin::FenceExpired) && invalid == Err(13)); // checks initialization_pin_budget_result with check_initialization_pin_budget in workspace_attempt::initialization_read_failures_never_select_settlement
}

}
