//! Half-open intervals in UTC seconds.

#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("range_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Range {
    pub from: u64,
    pub to: u64,
}

impl Range {
    /// Rule — Return the number of seconds in the half-open interval.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures range_seconds_rule(self, result)))]
    pub fn seconds(self) -> u64 {
        self.to.saturating_sub(self.from)
    }

    /// Rule — Preserve the later start and clip the intersection end to both source ends.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures range_intersection_rule(self, other, result)))]
    pub fn intersect(self, other: Self) -> Self {
        let from = self.from.max(other.from);
        Self {
            from,
            to: self.to.min(other.to).max(from),
        }
    }
}
