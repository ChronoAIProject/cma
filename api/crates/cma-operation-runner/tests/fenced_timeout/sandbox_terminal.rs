use cma_operation_runner::fenced_timeout::{
    sandbox_terminal_rules::{
        sandbox_forward_receipt, sandbox_rollback_receipt, sandbox_terminal_trace,
        SandboxForwardReceipt, SandboxRollbackReceipt,
    },
    Confirmed,
};
use cma_sandbox_domain::lease::MajorOpKind::*;

type Forward = SandboxForwardReceipt<Box<&'static str>, u8, u16, u32, u64>;
type Rollback = SandboxRollbackReceipt<Box<&'static str>, u16, u64>;

#[test]
fn terminal_route_keeps_the_kind_and_exact_receipt() {
    let receipt = Box::new("cold-bootstrap-receipt");
    let address = std::ptr::from_ref(receipt.as_ref());
    let Some(Forward::ColdCreate(kept)) =
        sandbox_forward_receipt(ProvisionSandbox, Forward::ColdCreate(receipt))
    else {
        panic!("Cold receipt was refused");
    };
    assert_eq!(std::ptr::from_ref(kept.as_ref()), address);
    assert_eq!(
        sandbox_forward_receipt(ClaimPreparedSandbox, Forward::ColdCreate(kept)),
        None
    );
    assert_eq!(
        sandbox_forward_receipt(ClaimPreparedSandbox, Forward::PreparedCreate(7)),
        Some(Forward::PreparedCreate(7))
    );
    assert_eq!(
        sandbox_forward_receipt(PauseSandbox, Forward::Pause(11)),
        Some(Forward::Pause(11))
    );
    assert_eq!(
        sandbox_forward_receipt(ReviveSandbox, Forward::Revive(13)),
        Some(Forward::Revive(13))
    );
    assert_eq!(
        sandbox_forward_receipt(UpdateSandboxImage, Forward::ImageUpdate(17)),
        Some(Forward::ImageUpdate(17))
    );
    assert_eq!(
        sandbox_forward_receipt(RetireSandbox, Forward::ImageUpdate(17)),
        None
    );

    for kind in [ProvisionSandbox, ClaimPreparedSandbox] {
        let receipt = Box::new("create-rollback-receipt");
        let address = std::ptr::from_ref(receipt.as_ref());
        let Some(Rollback::Create(kept)) =
            sandbox_rollback_receipt(kind, Rollback::Create(receipt))
        else {
            panic!("Create rollback receipt was refused");
        };
        assert_eq!(std::ptr::from_ref(kept.as_ref()), address);
    }
    assert_eq!(
        sandbox_rollback_receipt(PauseSandbox, Rollback::Pause),
        Some(Rollback::Pause)
    );
    assert_eq!(
        sandbox_rollback_receipt(ReviveSandbox, Rollback::Revive(23)),
        Some(Rollback::Revive(23))
    );
    assert_eq!(
        sandbox_rollback_receipt(UpdateSandboxImage, Rollback::ImageUpdate(29)),
        Some(Rollback::ImageUpdate(29))
    );
    assert_eq!(
        sandbox_rollback_receipt(ProvisionSandbox, Rollback::Pause),
        None
    );
}

#[test]
fn terminal_dispatch_trace_is_only_for_applied() {
    assert_eq!(
        sandbox_terminal_trace::<u8>(&Ok(Confirmed::Applied(()))),
        Some("terminal_applied")
    );
    for observed in [
        Ok(Confirmed::Replayed(())),
        Ok(Confirmed::StaleFence),
        Ok(Confirmed::Superseded),
        Err(17),
    ] {
        assert_eq!(sandbox_terminal_trace(&observed), None);
    }
}
