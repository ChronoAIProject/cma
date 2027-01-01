//! Decide what to scan, stage and qualify from current expiry evidence.

use layer2_core::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("expiry_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_page_enabled(buckets, limit, result)))]
pub fn scan_expiry_page(buckets: usize, limit: u16) -> bool {
    buckets != 0 && limit != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_scan_wraps(examined, limit, result)))]
pub fn reset_expiry_cursor(examined: u16, limit: u16) -> bool {
    examined < limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_settlement_counted(applied, result)))]
pub fn count_expiry_settlement(applied: Option<OutboxStatus>) -> bool {
    matches!(applied, Some(OutboxStatus::Settled))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpiryStageCheck {
    CurrentShard(bool),
    ExactWrite(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_stage_gate(check, result)))]
pub fn expiry_stage_allows(check: ExpiryStageCheck) -> bool {
    match check {
        ExpiryStageCheck::CurrentShard(current) => current,
        ExpiryStageCheck::ExactWrite(matched) => matched == 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpiryReceiptCheck {
    Debt {
        credential: bool,
        parked: bool,
    },
    Hold {
        fields: usize,
        reauthorization: bool,
        time_present: bool,
    },
    SealedParent(bool),
    LinkedGuard(Option<bool>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expiry_receipt_gate(check, result)))]
pub fn expiry_receipt_allows(check: ExpiryReceiptCheck) -> bool {
    match check {
        ExpiryReceiptCheck::Debt { credential, parked } => credential && parked,
        ExpiryReceiptCheck::Hold {
            fields,
            reauthorization,
            time_present,
        } => fields == 2 && reauthorization && time_present,
        ExpiryReceiptCheck::SealedParent(sealed) => sealed,
        ExpiryReceiptCheck::LinkedGuard(linked) => linked.unwrap_or(true),
    }
}
