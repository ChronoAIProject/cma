//! Which times a new cleanup debt records.

use cma_types::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only a debt that starts as pending records its activation, at the time of its insert.
#[cfg_attr(verus_keep_ghost, verus_spec(activated => ensures first_activation_rule(status, now_ms, activated)))]
pub fn first_activation(status: OutboxStatus, now_ms: i64) -> Option<i64> {
    match status {
        OutboxStatus::Pending => Some(now_ms),
        OutboxStatus::GuardPending | OutboxStatus::Settled | OutboxStatus::DeadLetter => None,
    }
}
