//! Decide what an observer learns about an owner: its remaining lease time and the text of a renewal record.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_observation_spec.rs");

/// Rule — An observed owner is reported with its exact remaining time only if that time is present and not negative.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures remaining_lease_result(remaining_ms, kept)))]
pub fn remaining_lease_ms(remaining_ms: Option<i64>) -> Option<u64> {
    match remaining_ms {
        Some(millis) if millis >= 0 => Some(millis as u64),
        _ => None,
    }
}

/// How a renewal is named in its timing and failure records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenewalText {
    pub operation: &'static str,
    pub failure: &'static str,
    pub names_one_owner: bool,
}

/// Rule — A renewal without a batch is recorded under its one owner. Any batch, even of one owner, is recorded as a batch.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures renewal_text_result(batch_owners, text)))]
pub fn renewal_text(batch_owners: Option<usize>) -> RenewalText {
    match batch_owners {
        None => RenewalText {
            operation: "renew",
            failure: "Agent ownership renewal failed",
            names_one_owner: true,
        },
        Some(_) => RenewalText {
            operation: "renew_batch",
            failure: "Agent ownership batch renewal failed",
            names_one_owner: false,
        },
    }
}
