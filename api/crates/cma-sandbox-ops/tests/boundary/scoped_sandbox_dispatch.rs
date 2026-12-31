use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
    original_quiescence_required, scoped_sandbox_route, ScopedSandboxRoute,
};

#[test]
fn numbered_dispatch_preserves_prepared_and_cold_separation() {
    use MajorOpKind::*;
    use ScopedSandboxRoute::*;
    for (kind, expected) in [
        (ProvisionSandbox, ColdCreate),
        (ClaimPreparedSandbox, PreparedCreate),
        (PauseSandbox, Pause),
        (ReviveSandbox, Revive),
        (UpdateSandboxImage, ImageUpdate),
        (RetireSandbox, Unsupported),
        (CreateWorkspace, Unsupported),
        (RemoveWorkspace, Unsupported),
        (StartAgent, Unsupported),
        (Turn, Unsupported),
        (StopAgent, Unsupported),
        (RestartAgent, Unsupported),
        (DeleteAgent, Unsupported),
    ] {
        assert_eq!(scoped_sandbox_route(kind), expected);
    }
}

#[test]
fn only_recovery_without_receipt_requires_original_quiescence() {
    assert!(!original_quiescence_required::<()>(None));
    assert!(original_quiescence_required::<()>(Some(None)));
    assert!(!original_quiescence_required(Some(Some(&()))));
}

#[test]
fn publication_carries_only_the_exact_typed_receipt() {
    use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
        scoped_publication_receipt, ScopedSandboxReceipt::*,
    };
    use MajorOpKind::*;

    for kind in [
        ProvisionSandbox,
        ClaimPreparedSandbox,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        for receipt in [
            ColdCreate(1),
            PreparedCreate(2),
            Pause(3),
            Revive(4),
            ImageUpdate(5),
        ] {
            let expected = match (&receipt, kind) {
                (ColdCreate(1), ProvisionSandbox) => Some(ColdCreate(1)),
                (PreparedCreate(2), ClaimPreparedSandbox) => Some(PreparedCreate(2)),
                (Pause(3), PauseSandbox) => Some(Pause(3)),
                (Revive(4), ReviveSandbox) => Some(Revive(4)),
                (ImageUpdate(5), UpdateSandboxImage) => Some(ImageUpdate(5)),
                _ => None,
            };
            assert_eq!(scoped_publication_receipt(kind, receipt), expected);
        }
    }
}

#[test]
fn rollback_carries_only_the_exact_typed_receipt() {
    use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
        scoped_rollback_receipt, ScopedRollbackReceipt::*,
    };
    use MajorOpKind::*;

    for kind in [
        ProvisionSandbox,
        ClaimPreparedSandbox,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        for receipt in [Create(3), Pause, Revive(5), ImageUpdate(7)] {
            let expected = match (&receipt, kind) {
                (Create(3), ProvisionSandbox | ClaimPreparedSandbox) => Some(Create(3)),
                (Pause, PauseSandbox) => Some(Pause),
                (Revive(5), ReviveSandbox) => Some(Revive(5)),
                (ImageUpdate(7), UpdateSandboxImage) => Some(ImageUpdate(7)),
                _ => None,
            };
            assert_eq!(scoped_rollback_receipt(kind, receipt), expected);
        }
    }
}
