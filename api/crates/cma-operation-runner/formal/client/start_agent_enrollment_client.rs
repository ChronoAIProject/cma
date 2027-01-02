use cma_operation_runner::fenced_timeout::start_agent_enrollment::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_tool_scope() {
    let created: Result<u8, u16> = Ok(11);
    let failed: Result<u8, u16> = Err(7);
    let missing = startup_tool_scope_step(None::<u8>, Some(&created), Some(true));
    let read = startup_tool_scope_step(Some(5u8), None::<&Result<u8, u16>>, Some(true));
    let absent = startup_tool_scope_step(Some(5u8), Some(&failed), Some(true));
    let inspect = startup_tool_scope_step(Some(5u8), Some(&created), None);
    let rejected = startup_tool_scope_step(Some(5u8), Some(&created), Some(false));
    let admitted = startup_tool_scope_step(Some(5u8), Some(&created), Some(true));
    assert(missing is Refuse && absent is Refuse && rejected is Refuse
        && (read matches StartupToolScopeStep::ReadCreation(parent) && parent == 5));
    assert(inspect == StartupToolScopeStep::CheckLineage(5, 11) && admitted == StartupToolScopeStep::ReadCredential(5, 11)); // checks startup_tool_scope_result with start_agent_enrollment_client::check_startup_tool_scope in start_agent_enrollment::tool_scope_checks_creation_before_credential
}

pub fn check_startup_tool_clock() {
    let accepted = startup_tool_clock(Ok::<u64, u8>(17));
    let refused = startup_tool_clock(Err::<u64, u8>(7));
    assert(accepted == Some(17) && refused is None); // checks startup_tool_clock_result with start_agent_enrollment_client::check_startup_tool_clock in start_agent_enrollment::tool_clock_preserves_elapsed_seconds
}

pub fn check_startup_retained_tool() {
    let request = startup_retained_tool_step(None, Some(5u8), Some(true));
    let wrong = startup_retained_tool_step(Some(false), Some(5u8), Some(true));
    let missing = startup_retained_tool_step(Some(true), None::<u8>, Some(true));
    let check = startup_retained_tool_step(Some(true), Some(5u8), None);
    let refused = startup_retained_tool_step(Some(true), Some(5u8), Some(false));
    let accepted = startup_retained_tool_step(Some(true), Some(5u8), Some(true));
    assert(request is ReadIdentity && wrong is Refuse && missing is Refuse && refused is Refuse);
    assert(check == StartupRetainedToolStep::CheckFence(5) && accepted is Accept); // checks startup_retained_tool_result with start_agent_enrollment_client::check_startup_retained_tool in start_agent_enrollment::retained_tool_checks_request_before_the_actual_agent_fence
}

}
