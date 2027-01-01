//! Custody and effect order for refusing an undispatched command.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::super::command_row_rules::ADMITTED;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An admitted command with a retained Revive field is owned by that Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unclaimed_revive_custody(status, has_revive, result)))]
pub fn revive_owns_command(status: Option<&str>, has_revive: bool) -> bool {
    match status {
        Some(status) => status == ADMITTED && has_revive,
        None => false,
    }
}

// Rule — Refuse only the original receipt and its exact idempotency key.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |observed: &'a Receipt, expected: &'a Receipt| #[trigger] same_receipt.requires((observed, expected)),
    ensures unclaimed_refusal_identity(observed, expected, observed_key, expected_key, same_receipt, result),
))]
pub fn retains_refusal_identity<'a, Receipt, MatchReceipt: Fn(&'a Receipt, &'a Receipt) -> bool>(
    observed: &'a Receipt,
    expected: &'a Receipt,
    observed_key: &str,
    expected_key: &str,
    same_receipt: MatchReceipt,
) -> bool {
    same_receipt(observed, expected) && observed_key == expected_key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefusalWrite {
    FenceParent,
    WriteCommand,
    ReleaseBudget,
}

// Rule — Fence the parent before writing the command. Release the reserve after the command write.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures unclaimed_refusal_write_order(plan)))]
pub fn refusal_writes() -> [RefusalWrite; 3] {
    [
        RefusalWrite::FenceParent,
        RefusalWrite::WriteCommand,
        RefusalWrite::ReleaseBudget,
    ]
}
