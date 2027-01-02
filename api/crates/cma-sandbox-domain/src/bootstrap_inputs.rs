//! Immutable Sandbox inputs for provisioning and runtime attachment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bootstrap_inputs_spec.rs");

/// Rule — Admit provisioning execution only within the original command, total and clone bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provisioning_execution_valid_result(command, total, depth, result)))]
pub fn provisioning_execution_valid(command: u64, total: u64, depth: u32) -> bool {
    command >= 1
        && command <= 600
        && total >= command
        && total <= 1_800
        && depth >= 1
        && depth <= 1_000
}

/// Rule — Only an unreleased Home can borrow the original receipt for attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_attachment_receipt_result(released, receipt, result)))]
pub fn home_attachment_receipt<T>(released: bool, receipt: Option<T>) -> Option<T> {
    if released {
        None
    } else {
        receipt
    }
}
