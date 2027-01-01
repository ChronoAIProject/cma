//! Scope existing-Sandbox provisioning before creating a child Workspace.

use cma_sandbox_domain::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("existing_sandbox_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExistingSandboxRequest<'a> {
    Missing,
    Authorize(&'a str),
}

/// Rule — Refuse a missing request before authorization. An admitted request reads only its original Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures existing_sandbox_request_rule(requested, result)))]
pub fn existing_sandbox_request(requested: Option<&str>) -> ExistingSandboxRequest<'_> {
    match requested {
        None => ExistingSandboxRequest::Missing,
        Some(id) => ExistingSandboxRequest::Authorize(id),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuthorizedExistingSandbox<S, E> {
    Refused(E),
    MachineConflict,
    CheckScopes(S),
}

/// Rule — Keep the original authorization refusal; only a successful fixed-image Sandbox may check its effective scopes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures existing_sandbox_machine_rule(authorization, machine_included, result)))]
pub fn authorized_existing_sandbox<S, E>(
    authorization: Result<S, E>,
    machine_included: bool,
) -> AuthorizedExistingSandbox<S, E> {
    match authorization {
        Err(error) => AuthorizedExistingSandbox::Refused(error),
        Ok(_) if machine_included => AuthorizedExistingSandbox::MachineConflict,
        Ok(sandbox) => AuthorizedExistingSandbox::CheckScopes(sandbox),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExistingWorkspaceRoute {
    Ready,
    Poll,
    Failed,
}

/// Rule — Only the actual Preparing Workspace may be polled again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures existing_workspace_route_rule(status, result)))]
pub fn existing_workspace_route(status: WorkspaceStatus) -> ExistingWorkspaceRoute {
    match status {
        WorkspaceStatus::Ready => ExistingWorkspaceRoute::Ready,
        WorkspaceStatus::Preparing => ExistingWorkspaceRoute::Poll,
        _ => ExistingWorkspaceRoute::Failed,
    }
}
