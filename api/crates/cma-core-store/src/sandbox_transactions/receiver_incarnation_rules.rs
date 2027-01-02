//! Decide the stored epoch of one Sandbox receiver.

use cma_kit_mongo::integer::signed_value;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("receiver_incarnation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct EpochOutOfRange;

/// Rule — A context without an owner expects no stored epoch. Any other epoch must fit the stored integer.
#[cfg_attr(verus_keep_ghost, verus_spec(expected => ensures expected_receiver_epoch_rule(owner_epoch, expected)))]
pub fn expected_receiver_epoch(owner_epoch: u64) -> Result<Option<i64>, EpochOutOfRange> {
    if owner_epoch == 0 {
        return Ok(None);
    }
    match signed_value(owner_epoch) {
        Some(epoch) => Ok(Some(epoch)),
        None => Err(EpochOutOfRange),
    }
}
