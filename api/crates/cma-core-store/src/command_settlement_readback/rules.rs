#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A settled command readback keeps exactly the original receipt and dispatch at a nonregressing revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == settled_readback_rule(terminal, revision, expected_revision, receipt_matches, dispatch_matches)))]
pub fn settled_readback_matches(
    terminal: bool,
    revision: u64,
    expected_revision: u64,
    receipt_matches: bool,
    dispatch_matches: bool,
) -> bool {
    terminal && revision >= expected_revision && receipt_matches && dispatch_matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CausalSession;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PrimaryMajorityRead<'a> {
    pub command_id: &'a str,
}

// Rule — The ordered read uses a causal session and selects the exact command key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_readback_order_rule(command_id, result)))]
pub fn readback_order(command_id: &str) -> (CausalSession, PrimaryMajorityRead<'_>) {
    (CausalSession, PrimaryMajorityRead { command_id })
}
