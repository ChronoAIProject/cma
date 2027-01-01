verus! {

pub open spec fn workspace_admission_status_rule(kind: WorkspaceAdmissionKind, status: SandboxStatus) -> bool {
    if kind is SandboxProfile { status is Provisioning } else { status is Active }
}

pub open spec fn workspace_admission_route_rule(
    kind: WorkspaceAdmissionKind, status: SandboxStatus, capture_held: bool,
    origin: &SandboxOrigin, runtime_present: bool, phase: Option<OpExecPhase>,
    route: WorkspaceAdmissionRoute<'_>,
) -> bool {
    match route {
        WorkspaceAdmissionRoute::Ordinary => !(kind is SandboxProfile),
        WorkspaceAdmissionRoute::Lifecycle(operation) => kind is SandboxProfile
            && !capture_held && match origin {
                SandboxOrigin::Lifecycle { operation_id } => operation@ == operation_id@,
                _ => false,
            },
        WorkspaceAdmissionRoute::Profile(allowed) => kind is SandboxProfile
            && if capture_held { !allowed } else {
                &&& !(origin is Lifecycle)
                &&& allowed == (status is Provisioning && runtime_present && phase is Some && phase->0 is Executing)
            },
    }
}

}
