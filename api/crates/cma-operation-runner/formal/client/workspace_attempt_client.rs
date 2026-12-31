use cma_sandbox_domain::lease::OpExecPhase;
use cma_operation_runner::workspace::attempt::{
    initialization_request_allowed, initialization_send_action, initialization_target_action,
    inspection_retry, rollback_phase, setup_timeouts, InitializationAttempt,
};

verus! {

pub fn check_rollback_phase(phase: OpExecPhase) {
    let fencing = rollback_phase(OpExecPhase::FencingRollback);
    assert(fencing); // checks rollback_phase_result with check_rollback_phase in workspace_attempt::initialization_keeps_the_effect_order_and_exact_second_budget
    let executing = rollback_phase(OpExecPhase::Executing);
    assert(!executing);
    let permitted = rollback_phase(phase);
    assert(permitted <==> phase is FencingRollback);
}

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

}
