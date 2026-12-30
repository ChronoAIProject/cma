//! Replay and rank decisions over the fields read by the ledger writer.

#[cfg(verus_keep_ghost)]
include!("ledger_admission_spec.rs");

use crate::enforcement::{
    allow_receiver_reexecution, exact_bytes, ledger_replay, ReplayAdmission, ReplayIdentity,
};

/// The actual receipt fields read together by SQLite.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredReceipt {
    pub scope: String,
    pub action: String,
    pub origin: Vec<u8>,
    pub fingerprint: Vec<u8>,
    pub parents: [i64; 2],
    pub generation: Vec<u8>,
    pub boot_id: Option<String>,
    pub rank: i64,
    pub descendants: i64,
    pub state: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiptAdmission<'a> {
    Fresh,
    Replay(&'a StoredReceipt),
}

/// Select replay with the exact receipt, or fresh admission after a missing read.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures observed_receipt_admission_rule(stored, plan)))]
pub fn observed_receipt_admission(stored: &Option<StoredReceipt>) -> ReceiptAdmission<'_> {
    match stored {
        Some(receipt) => ReceiptAdmission::Replay(receipt),
        None => ReceiptAdmission::Fresh,
    }
}

/// A stale parent is reported only after the immutable operation identity matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_ledger_replay_rule(stored, offered, recorded_parents, current_parents, result)))]
pub fn observed_ledger_replay(
    stored: ReplayIdentity<'_>,
    offered: ReplayIdentity<'_>,
    recorded_parents: [i64; 2],
    current_parents: [i64; 2],
) -> ReplayAdmission {
    ledger_replay(
        stored,
        offered,
        recorded_parents[0] == current_parents[0] && recorded_parents[1] == current_parents[1],
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayReceiver {
    Retain,
    Rebind,
    Refuse,
}

/// A replay keeps the original receiver unless its binding changes.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures replay_receiver_plan_rule(sandbox, action@, accepted, current, prior, next, plan)))]
pub fn replay_receiver_plan(
    sandbox: bool,
    action: &[u8],
    accepted: u64,
    current: u64,
    prior: (&[u8], Option<&str>),
    next: (&[u8], Option<&str>),
) -> ReplayReceiver {
    let same_boot = match (prior.1, next.1) {
        (None, None) => true,
        (Some(left), Some(right)) => exact_bytes(left.as_bytes(), right.as_bytes()),
        _ => false,
    };
    if exact_bytes(prior.0, next.0) && same_boot {
        ReplayReceiver::Retain
    } else if allow_receiver_reexecution(sandbox, action, accepted, current, prior, next) {
        ReplayReceiver::Rebind
    } else {
        ReplayReceiver::Refuse
    }
}

impl ReceiptAdmission<'_> {
    /// A replay retains its receipt's rank. A fresh admission takes the allocated rank.
    #[cfg_attr(verus_keep_ghost, verus_spec(rank => ensures ledger_admission_rank_rule(self, allocated, rank)))]
    pub fn rank(self, allocated: i64) -> i64 {
        match self {
            Self::Replay(receipt) => receipt.rank,
            Self::Fresh => allocated,
        }
    }
}
