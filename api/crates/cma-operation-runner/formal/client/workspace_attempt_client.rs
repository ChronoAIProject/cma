use cma_operation_runner::workspace::attempt::{initialization_request_allowed, inspection_retry, setup_timeouts};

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

}
