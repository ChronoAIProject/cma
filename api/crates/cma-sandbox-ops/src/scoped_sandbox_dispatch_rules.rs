//! Route numbered Sandbox effects from the admitted operation kind.

use cma_sandbox_domain::lease::MajorOpKind;

use crate::worker::lifecycle::unpublished_recovery_rules::unsettled_recovery;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scoped_sandbox_dispatch_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopedSandboxRoute {
    ColdCreate,
    PreparedCreate,
    Pause,
    Revive,
    ImageUpdate,
    Unsupported,
}

// Rule — Select the exact provider leg for each admitted numbered Sandbox operation.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures scoped_sandbox_route_rule(kind, route)))]
pub fn scoped_sandbox_route(kind: MajorOpKind) -> ScopedSandboxRoute {
    match kind {
        MajorOpKind::ProvisionSandbox => ScopedSandboxRoute::ColdCreate,
        MajorOpKind::ClaimPreparedSandbox => ScopedSandboxRoute::PreparedCreate,
        MajorOpKind::PauseSandbox => ScopedSandboxRoute::Pause,
        MajorOpKind::ReviveSandbox => ScopedSandboxRoute::Revive,
        MajorOpKind::UpdateSandboxImage => ScopedSandboxRoute::ImageUpdate,
        _ => ScopedSandboxRoute::Unsupported,
    }
}

// Rule — An image update quiesces the original runtime only for a persisted recovery awaiting its receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures original_quiescence_required_rule(recovery, required)))]
pub fn original_quiescence_required<T>(recovery: Option<Option<&T>>) -> bool {
    match recovery {
        Some(receipt) => unsettled_recovery(receipt),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image> {
    ColdCreate(Cold),
    PreparedCreate(Prepared),
    Pause(Pause),
    Revive(Revive),
    ImageUpdate(Image),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum ScopedRollbackReceipt<Create, Revive, Image> {
    Pause,
    Revive(Revive),
    ImageUpdate(Image),
    Create(Create),
}

// Rule — Phase C accepts and moves the original receipt only for its exact admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_publication_receipt_rule(kind, receipt, result)))]
pub fn scoped_publication_receipt<Cold, Prepared, Pause, Revive, Image>(
    kind: MajorOpKind,
    receipt: ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image>,
) -> Option<ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image>> {
    match (scoped_sandbox_route(kind), &receipt) {
        (ScopedSandboxRoute::ColdCreate, ScopedSandboxReceipt::ColdCreate(_))
        | (ScopedSandboxRoute::PreparedCreate, ScopedSandboxReceipt::PreparedCreate(_))
        | (ScopedSandboxRoute::Pause, ScopedSandboxReceipt::Pause(_))
        | (ScopedSandboxRoute::Revive, ScopedSandboxReceipt::Revive(_))
        | (ScopedSandboxRoute::ImageUpdate, ScopedSandboxReceipt::ImageUpdate(_)) => Some(receipt),
        _ => None,
    }
}

// Rule — Phase R accepts its exact rollback receipt; both Create routes share the original Create receipt type.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_rollback_receipt_rule(kind, receipt, result)))]
pub fn scoped_rollback_receipt<Create, Revive, Image>(
    kind: MajorOpKind,
    receipt: ScopedRollbackReceipt<Create, Revive, Image>,
) -> Option<ScopedRollbackReceipt<Create, Revive, Image>> {
    match (scoped_sandbox_route(kind), &receipt) {
        (
            ScopedSandboxRoute::ColdCreate | ScopedSandboxRoute::PreparedCreate,
            ScopedRollbackReceipt::Create(_),
        )
        | (ScopedSandboxRoute::Pause, ScopedRollbackReceipt::Pause)
        | (ScopedSandboxRoute::Revive, ScopedRollbackReceipt::Revive(_))
        | (ScopedSandboxRoute::ImageUpdate, ScopedRollbackReceipt::ImageUpdate(_)) => Some(receipt),
        _ => None,
    }
}
