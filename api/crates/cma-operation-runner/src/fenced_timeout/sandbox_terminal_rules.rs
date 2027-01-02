//! Route the arrived Sandbox terminal receipt without changing its payload.

use super::Confirmed;
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_terminal_rules_spec.rs");

/// The unchanged typed forward receipts from the five timed Sandbox effects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxForwardReceipt<C, P, S, V, I> {
    ColdCreate(C),
    PreparedCreate(P),
    Pause(S),
    Revive(V),
    ImageUpdate(I),
}

/// Rule — The numbered kind and arrived receipt must match before the original receipt can enter its writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_forward_receipt_result(kind, receipt, result)))]
pub fn sandbox_forward_receipt<C, P, S, V, I>(
    kind: MajorOpKind,
    receipt: SandboxForwardReceipt<C, P, S, V, I>,
) -> Option<SandboxForwardReceipt<C, P, S, V, I>> {
    use SandboxForwardReceipt::*;
    match (kind, receipt) {
        (MajorOpKind::ProvisionSandbox, ColdCreate(receipt)) => Some(ColdCreate(receipt)),
        (MajorOpKind::ClaimPreparedSandbox, PreparedCreate(receipt)) => {
            Some(PreparedCreate(receipt))
        }
        (MajorOpKind::PauseSandbox, Pause(receipt)) => Some(Pause(receipt)),
        (MajorOpKind::ReviveSandbox, Revive(receipt)) => Some(Revive(receipt)),
        (MajorOpKind::UpdateSandboxImage, ImageUpdate(receipt)) => Some(ImageUpdate(receipt)),
        _ => None,
    }
}

/// The shared Create rollback receipt and the other operation-specific rollback receipts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxRollbackReceipt<C, V, I> {
    Pause,
    Revive(V),
    ImageUpdate(I),
    Create(C),
}

/// Rule — Either numbered Create kind uses the same Create rollback writer; other rollback receipts must match their exact kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_rollback_receipt_result(kind, receipt, result)))]
pub fn sandbox_rollback_receipt<C, V, I>(
    kind: MajorOpKind,
    receipt: SandboxRollbackReceipt<C, V, I>,
) -> Option<SandboxRollbackReceipt<C, V, I>> {
    use SandboxRollbackReceipt::*;
    match (kind, receipt) {
        (MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox, Create(receipt)) => {
            Some(Create(receipt))
        }
        (MajorOpKind::PauseSandbox, Pause) => Some(Pause),
        (MajorOpKind::ReviveSandbox, Revive(receipt)) => Some(Revive(receipt)),
        (MajorOpKind::UpdateSandboxImage, ImageUpdate(receipt)) => Some(ImageUpdate(receipt)),
        _ => None,
    }
}

/// Rule — Only a newly Applied terminal write emits the forward terminal trace, including an exact Store readback disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_terminal_trace_result(publication, result)))]
pub fn sandbox_terminal_trace<E>(publication: &Result<Confirmed<()>, E>) -> Option<&'static str> {
    if matches!(publication, Ok(Confirmed::Applied(()))) {
        Some("terminal_applied")
    } else {
        None
    }
}
