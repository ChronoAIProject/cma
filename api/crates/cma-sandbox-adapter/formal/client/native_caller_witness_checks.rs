use cma_sandbox_adapter::native_caller_witness_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_wire_routes() {
    let workspace = witness_route(true, "/runtime/workspaces/initialize");
    let agent = witness_route(true, "/runtime/agents/open-complete");
    let read = witness_route(false, "/runtime/workspaces/initialize");
    let suffixed = witness_route(true, "/runtime/agents/open-complete/");
    proof {
        reveal_strlit("/runtime/agents/open-complete/");
        reveal_strlit("/runtime/agents/open-complete");
        reveal_strlit("/runtime/workspaces/initialize");
    }
    assert(workspace == Some(WitnessRoute::Workspace) && agent == Some(WitnessRoute::Agent) // checks witness_route_rule with native_caller_witness_checks::checks_wire_routes in native_caller_witness::capture_uses_exact_method_and_path
        && read is None && suffixed is None);
}

pub fn checks_unrelated_scope_is_ignored() {
    let workspace = witness_scope(WitnessRoute::Workspace, Some("work"), Some("agent"));
    let agent = witness_scope(WitnessRoute::Agent, Some("work"), Some("agent"));
    let missing = witness_scope(WitnessRoute::Workspace, None, Some("agent"));
    assert(workspace is Some && workspace->Some_0@ == "work"@ // checks witness_scope_rule with native_caller_witness_checks::checks_unrelated_scope_is_ignored in native_caller_witness::both_routes_project_only_the_caller_witness_fields
        && agent is Some && agent->Some_0@ == "agent"@
        && missing is None);
}

pub fn checks_error_priority() {
    let previous = Some(RelayFailure::UnexpectedEof);
    let refuse = relay_cause_step(previous, Some((false, true, false, true)), RelayIoCause::Reset);
    let reset = relay_cause_step(previous, None, RelayIoCause::Reset);
    let eof = relay_cause_step(None, Some((false, false, false, true)), RelayIoCause::Eof);
    let broken_pipe = relay_cause_step(None, None, RelayIoCause::BrokenPipe);
    let aborted = relay_cause_step(previous, None, RelayIoCause::Aborted);
    assert(refuse == RelayTrace::Finish(None) // checks relay_cause_step_rule with native_caller_witness_checks::checks_error_priority in native_caller_witness::relay_closures_are_distinct_from_unrelated_io_errors
        && reset == RelayTrace::Finish(Some(RelayFailure::ConnectionReset))
        && eof == RelayTrace::Scan(previous)
        && broken_pipe == RelayTrace::Scan(Some(RelayFailure::IncompleteResponse))
        && aborted == RelayTrace::Scan(previous));
}

}
