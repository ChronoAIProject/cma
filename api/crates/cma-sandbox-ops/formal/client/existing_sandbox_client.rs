use cma_sandbox_domain::status::WorkspaceStatus;
use cma_sandbox_ops::existing_sandbox_rules::{
    authorized_existing_sandbox, existing_sandbox_request, existing_workspace_route,
    AuthorizedExistingSandbox, ExistingSandboxRequest,
};
use vstd::prelude::*;

verus! {

pub fn check_existing_sandbox_request_rule() {
    let absent = existing_sandbox_request(None);
    let ordinary = existing_sandbox_request(Some("original"));
    let supplied_empty = existing_sandbox_request(Some(""));
    let ghost exact = absent is Missing
        && match ordinary { ExistingSandboxRequest::Authorize(id) => id@ == "original"@, _ => false }
        && match supplied_empty { ExistingSandboxRequest::Authorize(id) => id@ == ""@, _ => false };
    assert(exact); // checks existing_sandbox_request_rule with check_existing_sandbox_request_rule in lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
}

pub fn check_existing_sandbox_machine_rule() {
    let refused = authorized_existing_sandbox(Err::<u64, u8>(7), true);
    let machine = authorized_existing_sandbox(Ok::<u64, u8>(42), true);
    let original = authorized_existing_sandbox(Ok::<u64, u8>(42), false);
    let ghost exact = machine is MachineConflict
        && match refused { AuthorizedExistingSandbox::Refused(error) => error == 7, _ => false }
        && match original { AuthorizedExistingSandbox::CheckScopes(sandbox) => sandbox == 42, _ => false };
    assert(exact); // checks existing_sandbox_machine_rule with check_existing_sandbox_machine_rule in lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
}

pub fn check_existing_workspace_route_rule() {
    let ready = existing_workspace_route(WorkspaceStatus::Ready);
    let pending = existing_workspace_route(WorkspaceStatus::Preparing);
    let refused = existing_workspace_route(WorkspaceStatus::Failed);
    assert(ready is Ready && pending is Poll && refused is Failed); // checks existing_workspace_route_rule with check_existing_workspace_route_rule in lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
}

}
