use cma_sandbox_domain::sandbox::workspace_admission::{
    workspace_admission_route, WorkspaceAdmissionKind, WorkspaceAdmissionRoute,
};
use cma_sandbox_domain::sandbox_origin::SandboxOrigin;
use cma_sandbox_domain::{OpExecPhase, status::SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_workspace_admission_status() {
    let manual = WorkspaceAdmissionKind::Manual.allowed_status();
    let profile = WorkspaceAdmissionKind::SandboxProfile.allowed_status();
    assert(profile is Provisioning && manual is Active); // checks workspace_admission_status_rule with workspace_admission_client::check_workspace_admission_status in workspace_bootstrap::workspace_admission_keeps_original_routes
}

pub fn check_workspace_admission_route() {
    let origin = SandboxOrigin::Lifecycle { operation_id: "launch".to_owned() };
    let blocked = workspace_admission_route(
        WorkspaceAdmissionKind::SandboxProfile, SandboxStatus::Provisioning,
        true, &origin, true, Some(OpExecPhase::Executing),
    );
    let lifecycle = workspace_admission_route(
        WorkspaceAdmissionKind::SandboxProfile, SandboxStatus::Provisioning,
        false, &origin, false, None,
    );
    let ordinary = workspace_admission_route(
        WorkspaceAdmissionKind::Trigger, SandboxStatus::Active,
        true, &origin, false, None,
    );
    assert(match blocked { WorkspaceAdmissionRoute::Profile(allowed) => !allowed, _ => false }); // checks workspace_admission_route_rule with workspace_admission_client::check_workspace_admission_route in workspace_bootstrap::workspace_admission_keeps_original_routes
    assert(match lifecycle {
        WorkspaceAdmissionRoute::Lifecycle(operation) => operation@ == "launch"@,
        _ => false,
    });
    assert(ordinary is Ordinary);
}

}
