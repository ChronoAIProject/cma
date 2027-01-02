//! Plain field checks for the persisted lane release format.

use crate::warm_pool::{WarmPoolLane, LANE_RELEASE_ACTIVE_STATUS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lane_release_bson_policy_spec.rs");

/// Rule — Read the original persisted lane label and refuse every other spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_lane_label_rule(label, result),
))]
pub fn pool_lane_from_label(label: &str) -> Option<WarmPoolLane> {
    if label == "agent" {
        Some(WarmPoolLane::Agent)
    } else if label == "machine" {
        Some(WarmPoolLane::Machine)
    } else {
        None
    }
}

/// Rule — The persisted pointer accepts only the active lane release status.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_pool_lane_is_active_rule(label, result),
))]
pub fn stored_pool_lane_is_active(label: &str) -> bool {
    label == LANE_RELEASE_ACTIVE_STATUS
}

/// Rule — A stored count must be nonnegative and fit the receiving unsigned field.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_lane_count_rule(stored, maximum, result),
))]
pub fn pool_lane_count(stored: i64, maximum: u32) -> Option<u32> {
    if stored >= 0 && stored <= maximum as i64 {
        Some(stored as u32)
    } else {
        None
    }
}
