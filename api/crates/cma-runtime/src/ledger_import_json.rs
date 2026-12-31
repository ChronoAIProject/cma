//! Account for every JSON node and preserve the first inventory refusal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_json_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonAdmission {
    Capacity(u128),
    Invalid,
    CheckEnd,
}

// Rule — Give a new inventory document its full JSON node quota.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining =>
    ensures json_node_quota_rule(remaining),
))]
pub fn json_node_quota() -> Option<usize> {
    Some(4096)
}

// Rule — Consume one node, keeping exhaustion explicit even at zero remaining.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures json_node_charge_rule(remaining, next),
))]
pub fn json_node_charge(remaining: Option<usize>) -> Option<usize> {
    match remaining {
        Some(count) => count.checked_sub(1),
        None => None,
    }
}

// Rule — An exhausted quota takes precedence over the decoder and trailing input.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures json_admission_rule(remaining, decoded, result),
))]
pub fn json_admission<E>(remaining: Option<usize>, decoded: Result<(), E>) -> JsonAdmission {
    if remaining.is_none() {
        JsonAdmission::Capacity(4097)
    } else if decoded.is_err() {
        JsonAdmission::Invalid
    } else {
        JsonAdmission::CheckEnd
    }
}
