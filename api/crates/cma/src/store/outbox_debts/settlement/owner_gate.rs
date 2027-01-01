//! Decide whether the actual retained owner debts are closed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_gate_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(closed =>
    ensures outbox_owner_settlement_rule(no_missing, no_unresolved, closed),
))]
pub fn settlement_is_closed(no_missing: bool, no_unresolved: bool) -> bool {
    no_missing && no_unresolved
}
