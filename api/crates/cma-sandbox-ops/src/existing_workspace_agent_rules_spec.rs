verus! {

pub open spec fn workspace_agent_route_rule(recorded: Option<&str>, result: WorkspaceAgentRoute<'_>) -> bool {
    match (recorded, result) {
        (None, WorkspaceAgentRoute::Create) => true,
        (Some(id), WorkspaceAgentRoute::Read(target)) => target@ == id@,
        _ => false,
    }
}

pub open spec fn workspace_failure_route_rule<E,C>(
    error: WorkspaceServiceFailure<E,C>, result: WorkspaceFailureRoute<E,C>,
) -> bool {
    match result {
        WorkspaceFailureRoute::Forbidden => error is MissingWorkspace || error is MissingAgent,
        WorkspaceFailureRoute::Conflict(original) =>
            error == WorkspaceServiceFailure::WorkspaceNotReady(original)
            || error == WorkspaceServiceFailure::SandboxNotReady(original)
            || error == WorkspaceServiceFailure::LimitReached(original),
        WorkspaceFailureRoute::Connect(original) => error == WorkspaceServiceFailure::Connection(original),
        WorkspaceFailureRoute::Delegate(original) => error == WorkspaceServiceFailure::Other(original),
    }
}

}
