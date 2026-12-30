use cma_sandbox_ops::lifecycle_bootstrap::*;

#[test]
fn lifecycle_bootstrap_profile_rule() {
    let exact = |origin, profile, workspaces: &[(&str, u32)]| {
        lifecycle_bootstrap_profile(origin, "op", profile, ("s", 2), workspaces, ("w", 7))
    };
    assert!(exact(Some("op"), ("s", 2), &[("w", 7)]));
    assert!(!exact(None, ("s", 2), &[("w", 7)]));
    assert!(!exact(Some("old"), ("s", 2), &[("w", 7)]));
    assert!(!exact(Some("op"), ("s", 1), &[("w", 7)]));
    assert!(!exact(Some("op"), ("other", 2), &[("w", 7)]));
    assert!(!exact(Some("op"), ("s", 2), &[("w", 6)]));
    assert!(!exact(Some("op"), ("s", 2), &[("other", 7)]));
    assert!(!exact(Some("op"), ("s", 2), &[]));
    assert!(!exact(Some("op"), ("s", 2), &[("w", 7), ("w", 7)]));
}

#[test]
fn lifecycle_bootstrap_workspace_rule() {
    use BootstrapWorkspaceSelection::{Conflict, Exact, Missing};
    let candidate = BootstrapWorkspace {
        profile_slot: Some(0),
        parent: "s",
        profile: ("w", 7),
    };
    let other_slot = BootstrapWorkspace {
        profile_slot: Some(1),
        ..candidate
    };
    let foreign = BootstrapWorkspace {
        parent: "other",
        ..candidate
    };
    let stale = BootstrapWorkspace {
        profile: ("w", 6),
        ..candidate
    };
    let select =
        |page: &[BootstrapWorkspace<'_>]| lifecycle_bootstrap_workspace(page, "s", ("w", 7));
    assert_eq!(select(&[]), Missing);
    assert_eq!(select(&[other_slot]), Missing);
    assert_eq!(select(&[other_slot, candidate]), Exact(1));
    assert_eq!(select(&[candidate, other_slot]), Exact(0));
    assert_eq!(select(&[candidate, candidate]), Conflict);
    assert_eq!(select(&[foreign]), Conflict);
    assert_eq!(select(&[stale]), Conflict);
}

#[test]
fn bootstrap_parent_routes() {
    use cma_sandbox_domain::{
        lease::MajorOpKind::{ProvisionSandbox, ReviveSandbox},
        status::SandboxStatus::{Active, Provisioning, Retiring},
        OpExecPhase::{Executing, FencingRollback},
    };

    let cold = Some((ProvisionSandbox, Executing));
    let fenced = Some((ProvisionSandbox, FencingRollback));
    let foreign = Some((ReviveSandbox, FencingRollback));
    assert_eq!(
        bootstrap_admission(Provisioning, cold),
        BootstrapAdmission::ReserveUnderColdCreate
    );
    assert_eq!(
        bootstrap_admission(Provisioning, fenced),
        BootstrapAdmission::ReserveUnderColdCreate
    );
    assert_eq!(
        bootstrap_admission(Provisioning, None),
        BootstrapAdmission::ReadExisting
    );
    assert_eq!(
        bootstrap_admission(Retiring, cold),
        BootstrapAdmission::ParentFailed
    );
    assert_eq!(
        bootstrap_admission(Active, cold),
        BootstrapAdmission::ReadExisting
    );

    assert_eq!(
        bootstrap_recovery(Provisioning, fenced),
        BootstrapRecovery::AwaitRollback
    );
    assert_eq!(
        bootstrap_recovery(Provisioning, foreign),
        BootstrapRecovery::NotReady
    );
    assert_eq!(
        bootstrap_recovery(Provisioning, cold),
        BootstrapRecovery::NotReady
    );
    assert_eq!(
        bootstrap_recovery(Active, None),
        BootstrapRecovery::ReadExisting
    );
    assert_eq!(
        bootstrap_recovery(Retiring, fenced),
        BootstrapRecovery::NotReady
    );
}
