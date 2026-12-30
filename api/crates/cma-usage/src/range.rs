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

#[derive(Serialize, Deserialize)]
#[serde(remote = "Range", rename = "Range", deny_unknown_fields)]
struct RangeWire {
    from: u64,
    to: u64,
}

impl Serialize for Range {
    // formal: no decision — Encode the endpoints through the wire definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RangeWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for Range {
    // formal: no decision — Decode the endpoints through the wire definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RangeWire::deserialize(deserializer)
    }
}
