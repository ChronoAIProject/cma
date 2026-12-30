verus! {
pub open spec fn lifecycle_bootstrap_profile_rule(
    origin: Option<&str>,
    operation: &str,
    profile: (&str, u32),
    expected_profile: (&str, u32),
    workspaces: &[(&str, u32)],
    expected_workspace: (&str, u32),
    result: bool,
) -> bool {
    result <==> origin.is_some()
        && origin.unwrap()@ == operation@
        && profile.0@ == expected_profile.0@
        && profile.1 == expected_profile.1
        && workspaces@.len() == 1
        && workspaces@[0].0@ == expected_workspace.0@
        && workspaces@[0].1 == expected_workspace.1
}

pub open spec fn is_bootstrap_workspace(page: &[BootstrapWorkspace], index: int) -> bool {
    0 <= index < page@.len() && page@[index].profile_slot == Some(0)
}

pub open spec fn exact_bootstrap_workspace(
    page: &[BootstrapWorkspace], index: int, parent: &str, profile: (&str, u32),
) -> bool {
    is_bootstrap_workspace(page, index)
        && (forall|other: int| is_bootstrap_workspace(page, other) ==> other == index)
        && page@[index].parent@ == parent@
        && page@[index].profile.0@ == profile.0@
        && page@[index].profile.1 == profile.1
}

pub open spec fn lifecycle_bootstrap_workspace_rule(
    page: &[BootstrapWorkspace], parent: &str, profile: (&str, u32), result: BootstrapWorkspaceSelection,
) -> bool {
    match result {
        BootstrapWorkspaceSelection::Missing => forall|index: int| !is_bootstrap_workspace(page, index),
        BootstrapWorkspaceSelection::Conflict => exists|index: int| is_bootstrap_workspace(page, index)
            && (page@[index].parent@ != parent@ || page@[index].profile.0@ != profile.0@
                || page@[index].profile.1 != profile.1
                || (exists|other: int| is_bootstrap_workspace(page, other) && other != index)),
        BootstrapWorkspaceSelection::Exact(index) => exact_bootstrap_workspace(page, index as int, parent, profile),
    }
}

pub open spec fn bootstrap_admission_rule(
    status: SandboxStatus, lease: Option<(MajorOpKind, OpExecPhase)>, result: BootstrapAdmission,
) -> bool {
    let terminal = status is Failed || status is Retiring || status is Retired;
    let cold = status is Provisioning && lease.is_some() && lease.unwrap().0 is ProvisionSandbox;
    match result {
        BootstrapAdmission::ParentFailed => terminal,
        BootstrapAdmission::ReserveUnderColdCreate => cold,
        BootstrapAdmission::ReadExisting => !terminal && !cold,
    }
}

pub open spec fn bootstrap_recovery_rule(
    status: SandboxStatus, lease: Option<(MajorOpKind, OpExecPhase)>, result: BootstrapRecovery,
) -> bool {
    let fenced = status is Provisioning && matches!(lease, Some((MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback)));
    match result {
        BootstrapRecovery::AwaitRollback => fenced,
        BootstrapRecovery::ReadExisting => status is Active,
        BootstrapRecovery::NotReady => !fenced && !(status is Active),
    }
}
}
