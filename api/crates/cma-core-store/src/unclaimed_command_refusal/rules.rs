#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The matching Revive operation owns the outcome while an admitted command is parked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_custody_rule(admitted, revive, result)))]
pub fn revive_custody(admitted: bool, revive: bool) -> bool {
    admitted && revive
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedKey<'a>(pub &'a str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredKey<'a>(pub &'a str);

// Rule — Refusal can only affect the retained receipt and exact idempotency key that were requested.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_identity_rule(same_receipt, expected, stored, result)))]
pub fn refusal_identity(
    same_receipt: bool,
    expected: ExpectedKey<'_>,
    stored: StoredKey<'_>,
) -> bool {
    same_receipt && expected.0 == stored.0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefusalWrite {
    Parent,
    Source,
    ReleaseBudget,
}

// Rule — Release a command reserve only after the fenced refusal has been written.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_writes_rule(result)))]
pub fn refusal_writes() -> (RefusalWrite, RefusalWrite, RefusalWrite) {
    (
        RefusalWrite::Parent,
        RefusalWrite::Source,
        RefusalWrite::ReleaseBudget,
    )
}
