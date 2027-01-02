//! Exact bulk-write receipts for atomic claim admission and adoption.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_bulk_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolClaimBulkEffect {
    Admit { parent_write: bool },
    Adopt,
}

/// Rule — Accept the exact match and insert or delete receipt for the issued models.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_claim_bulk_receipt_rule(effect, matched, inserted, deleted, result),
))]
pub fn pool_claim_bulk_applied(
    effect: PoolClaimBulkEffect,
    matched: i64,
    inserted: i64,
    deleted: i64,
) -> bool {
    match effect {
        PoolClaimBulkEffect::Admit { parent_write } => {
            let expected_updates = if parent_write { 2 } else { 1 };
            matched == expected_updates && inserted == 2
        }
        PoolClaimBulkEffect::Adopt => matched == 3 && deleted == 1,
    }
}
