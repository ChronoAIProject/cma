//! Half-open intervals in UTC seconds.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("range_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub from: u64,
    pub to: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "Range", deny_unknown_fields)]
struct RangeWire {
    from: u64,
    to: u64,
}

impl Serialize for Range {
    // formal: blocked — Project each measurement into its stored Serde field. | allocation_range_and_usage_totals_keep_their_stored_shapes
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RangeWire {
            from: self.from,
            to: self.to,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Range {
    // formal: blocked — Decode the stored Serde fields before projecting the measurement. | allocation_range_and_usage_totals_keep_their_stored_shapes
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = RangeWire::deserialize(deserializer)?;
        Ok(Self {
            from: wire.from,
            to: wire.to,
        })
    }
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
