//! What a retained billing row says about the erasure of its owner.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A billing row is settled only when its windows are a list, the list is empty and nothing is
/// pending. `windows` is the length of the list, or nothing when the column holds no list.
#[cfg_attr(verus_keep_ghost, verus_spec(hold =>
    ensures erasure_billing_rule(pending, windows, unsettled, damaged, hold),
))]
pub fn billing_hold<B>(
    pending: bool,
    windows: Option<usize>,
    unsettled: B,
    damaged: B,
) -> Option<B> {
    match windows {
        None => Some(damaged),
        Some(0) if !pending => None,
        Some(_) => Some(unsettled),
    }
}
