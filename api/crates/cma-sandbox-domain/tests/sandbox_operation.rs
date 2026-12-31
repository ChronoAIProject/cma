use cma_sandbox_domain::lease::MajorOpKind::*;
use cma_sandbox_domain::sandbox_operation::{operation_owns_work, runtime_loss_revive};
use cma_sandbox_domain::status::SandboxStatus::*;

#[test]
fn only_current_lifecycle_keeps_the_matching_operation() {
    let statuses = [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ];
    let kinds = [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ];
    let accepted = [
        (Provisioning, ClaimPreparedSandbox),
        (Provisioning, ProvisionSandbox),
        (Pausing, PauseSandbox),
        (Reviving, ReviveSandbox),
        (Rotating, UpdateSandboxImage),
        (Retiring, RetireSandbox),
    ];
    for status in statuses {
        for kind in kinds {
            assert_eq!(
                operation_owns_work(status, kind),
                accepted.contains(&(status, kind))
            );
        }
    }
}

#[test]
fn only_a_canonical_revive_repairs_a_lost_runtime() {
    let lost = |kind, named| runtime_loss_revive(kind, named, 7, |named| named != 3);
    assert!(lost(MajorOpKind::ReviveSandbox, Some(7)));
    assert!(lost(MajorOpKind::ReviveSandbox, Some(0)));
    // A revision that the Sandbox has not reached, another name, no number
    assert!(!lost(MajorOpKind::ReviveSandbox, Some(8)));
    assert!(!lost(MajorOpKind::ReviveSandbox, Some(3)));
    assert!(!lost(MajorOpKind::ReviveSandbox, None));
    assert!(!lost(MajorOpKind::PauseSandbox, Some(7)));
}
