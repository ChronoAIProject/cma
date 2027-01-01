verus! {

pub open spec fn existing_sandbox_request_rule(requested: Option<&str>, result: ExistingSandboxRequest<'_>) -> bool {
    match (requested, result) {
        (None, ExistingSandboxRequest::Missing) => true,
        (Some(id), ExistingSandboxRequest::Authorize(original)) => original@ == id@,
        _ => false,
    }
}

pub open spec fn existing_sandbox_machine_rule<S, E>(
    authorization: Result<S, E>, machine_included: bool, result: AuthorizedExistingSandbox<S, E>,
) -> bool {
    match result {
        AuthorizedExistingSandbox::Refused(error) => authorization == Err(error),
        AuthorizedExistingSandbox::MachineConflict => machine_included && authorization.is_ok(),
        AuthorizedExistingSandbox::CheckScopes(sandbox) => !machine_included && authorization == Ok(sandbox),
    }
}

pub open spec fn existing_workspace_route_rule(status: WorkspaceStatus, result: ExistingWorkspaceRoute) -> bool {
    &&& (result is Ready <==> status is Ready)
    &&& (result is Poll <==> status is Preparing)
    &&& (result is Failed <==> !(status is Ready || status is Preparing))
}

}
