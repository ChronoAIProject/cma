//! Which retained records keep the erasure of a Sandbox waiting.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A row holds by its ledger or by its archive. The archive is read only when the ledger is free.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires row_is_readable(ledger, archive),
    ensures erasure_row_hold_rule(ledger, archive, held),
))]
pub fn row_holds<E, L: FnOnce() -> Result<bool, E>, A: FnOnce() -> bool>(
    ledger: L,
    archive: A,
) -> Result<bool, E> {
    match ledger() {
        Ok(true) => Ok(true),
        Ok(false) => Ok(archive()),
        Err(error) => Err(error),
    }
}

/// Inspect allocations only for a row without a retained hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimRowAction {
    Hold,
    ReadAllocations,
    Claim,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures erasure_claim_row_rule(row_holds, allocations, action),
))]
pub fn claim_row_action(row_holds: bool, allocations: Option<bool>) -> ClaimRowAction {
    if row_holds {
        return ClaimRowAction::Hold;
    }
    match allocations {
        None => ClaimRowAction::ReadAllocations,
        Some(true) => ClaimRowAction::Hold,
        Some(false) => ClaimRowAction::Claim,
    }
}
