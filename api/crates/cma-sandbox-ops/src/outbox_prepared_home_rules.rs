//! Preserve the original identity and settlement routes for a prepared Home.

use cma_types::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_prepared_home_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct PreparedHomeOrigin<'a> {
    pub sandbox: &'a str,
    pub operation: String,
    pub admitted: u64,
    pub write: u64,
}

// Rule — Prepared retirement retains its Sandbox, exact operation spelling and both fixed fences.
#[cfg_attr(verus_keep_ghost, verus_spec(origin => ensures prepared_home_origin_rule(sandbox, origin)))]
pub fn prepared_home_origin(sandbox: &str) -> PreparedHomeOrigin<'_> {
    let mut operation = String::new();
    operation.push_str("retire-prepared:");
    operation.push_str(sandbox);
    PreparedHomeOrigin {
        sandbox,
        operation,
        admitted: 1,
        write: 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct PreparedHomeReceipt<'a, R> {
    pub receipt: &'a R,
    pub native: Option<PreparedHomeNative<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct PreparedHomeNative<'a> {
    pub allocation: Option<&'a str>,
    pub uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub struct PreparedHomeTarget<'a, H, R> {
    pub allocation: &'a str,
    pub uid: &'a str,
    pub request: &'a H,
    pub receipt: &'a R,
}

// Rule — The original receipt, native allocation and UID must all belong to the same requested Home.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures prepared_home_target_rule(request, receipt, target)))]
pub fn prepared_home_target<'a, H, R>(
    request: &'a H,
    receipt: Option<PreparedHomeReceipt<'a, R>>,
) -> Option<PreparedHomeTarget<'a, H, R>> {
    let receipt = receipt?;
    let native = receipt.native?;
    let allocation = native.allocation?;
    Some(PreparedHomeTarget {
        allocation,
        uid: native.uid,
        request,
        receipt: receipt.receipt,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedHomeSettlement {
    Insert,
    AlreadySettled,
    UpdatePending,
    Superseded,
}

// Rule — A missing debt inserts, settled debt retains success, and only pending debt may be updated.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures prepared_home_settlement_rule(observed, route)))]
pub fn prepared_home_settlement(observed: Option<OutboxStatus>) -> PreparedHomeSettlement {
    match observed {
        None => PreparedHomeSettlement::Insert,
        Some(OutboxStatus::Settled) => PreparedHomeSettlement::AlreadySettled,
        Some(OutboxStatus::Pending) => PreparedHomeSettlement::UpdatePending,
        Some(OutboxStatus::GuardPending | OutboxStatus::DeadLetter) => {
            PreparedHomeSettlement::Superseded
        }
    }
}

// Rule — A prepared Home settlement update must match exactly one pending row.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures prepared_home_update_rule(count, matched)))]
pub fn prepared_home_update(count: u64) -> bool {
    count == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedAllocationFence {
    Open,
    Fenced,
    Missing,
}

// Rule — An adopted Sandbox keeps the allocation open before reading any prepared reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures prepared_home_adopted_rule(found, route)))]
pub fn prepared_home_adopted(found: bool) -> Option<PreparedAllocationFence> {
    if found {
        Some(PreparedAllocationFence::Open)
    } else {
        None
    }
}

// Rule — The prepared reservation fences allocation only when it exists with the exact retiring or retired status.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures prepared_home_reservation_rule(status, fence)))]
pub fn prepared_home_reservation(status: Option<&str>) -> PreparedAllocationFence {
    match status {
        None => PreparedAllocationFence::Missing,
        Some(status) if status == "retiring" || status == "retired" => {
            PreparedAllocationFence::Fenced
        }
        Some(_) => PreparedAllocationFence::Open,
    }
}
