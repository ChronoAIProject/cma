use cma_sandbox_ops::existing_workspace_agent_rules::{workspace_agent_route, workspace_failure_route, WorkspaceAgentRoute, WorkspaceFailureRoute, WorkspaceServiceFailure};
use vstd::prelude::*;

verus! {

pub fn check_workspace_agent_route_rule() {
    let missing = workspace_agent_route(None);
    let existing = workspace_agent_route(Some("actual-agent"));
    let recorded_empty = workspace_agent_route(Some(""));
    let ghost exact = missing is Create
        && match existing { WorkspaceAgentRoute::Read(id) => id@ == "actual-agent"@, _ => false }
        && match recorded_empty { WorkspaceAgentRoute::Read(id) => id@ == ""@, _ => false };
    assert(exact); // checks workspace_agent_route_rule with check_workspace_agent_route_rule in lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
}

pub fn check_workspace_failure_route_rule() {
    let missing_ws = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::MissingWorkspace);
    let missing_agent = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::MissingAgent);
    let workspace = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::WorkspaceNotReady(1));
    let sandbox = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::SandboxNotReady(2));
    let limit = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::LimitReached(3));
    let connection = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::Connection(4));
    let fallback = workspace_failure_route::<u8, u16>(WorkspaceServiceFailure::Other(5));
    let ghost exact = missing_ws is Forbidden && missing_agent is Forbidden
        && workspace == WorkspaceFailureRoute::Conflict(1)
        && sandbox == WorkspaceFailureRoute::Conflict(2)
        && limit == WorkspaceFailureRoute::Conflict(3)
        && connection == WorkspaceFailureRoute::Connect(4)
        && fallback == WorkspaceFailureRoute::Delegate(5);
    assert(exact); // checks workspace_failure_route_rule with check_workspace_failure_route_rule in lifecycle_readiness::contextual_workspace_failure_keeps_original_error
}

}
