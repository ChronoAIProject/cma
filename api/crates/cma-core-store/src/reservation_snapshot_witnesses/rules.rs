#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Witness {
    UnexpectedSeal,
    PreviousSeal,
    Creation,
    BelowStart,
    AboveHead,
    ActiveTail,
}

// Rule — Read the five retained lineage witnesses in storage order and add the active tail only when requested.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_witness_order_rule(active, result)))]
pub fn witnesses(active: bool) -> ([Witness; 5], Option<Witness>) {
    let tail = if active {
        Some(Witness::ActiveTail)
    } else {
        None
    };
    (
        [
            Witness::UnexpectedSeal,
            Witness::PreviousSeal,
            Witness::Creation,
            Witness::BelowStart,
            Witness::AboveHead,
        ],
        tail,
    )
}
