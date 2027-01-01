//! Preserve the Agent identity selected by a contextual Workspace operation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("existing_workspace_agent_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceAgentRoute<'a> {
    Create,
    Read(&'a str),
}

/// Rule — An operation that already records an Agent must reuse its exact ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_agent_route_rule(recorded, result)))]
pub fn workspace_agent_route(recorded: Option<&str>) -> WorkspaceAgentRoute<'_> {
    match recorded {
        Some(id) => WorkspaceAgentRoute::Read(id),
        None => WorkspaceAgentRoute::Create,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceServiceFailure<E, C> {
    MissingWorkspace,
    MissingAgent,
    WorkspaceNotReady(E),
    SandboxNotReady(E),
    LimitReached(E),
    Connection(C),
    Other(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceFailureRoute<E, C> {
    Forbidden,
    Conflict(E),
    Connect(C),
    Delegate(E),
}

/// Rule — Contextual missing resources are hidden, with the original conflicts and connection details preserved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_failure_route_rule(error, result)))]
pub fn workspace_failure_route<E, C>(error: WorkspaceServiceFailure<E, C>) -> WorkspaceFailureRoute<E, C> {
    match error {
        WorkspaceServiceFailure::MissingWorkspace | WorkspaceServiceFailure::MissingAgent =>
            WorkspaceFailureRoute::Forbidden,
        WorkspaceServiceFailure::WorkspaceNotReady(error)
        | WorkspaceServiceFailure::SandboxNotReady(error)
        | WorkspaceServiceFailure::LimitReached(error) => WorkspaceFailureRoute::Conflict(error),
        WorkspaceServiceFailure::Connection(error) => WorkspaceFailureRoute::Connect(error),
        WorkspaceServiceFailure::Other(error) => WorkspaceFailureRoute::Delegate(error),
    }
}
