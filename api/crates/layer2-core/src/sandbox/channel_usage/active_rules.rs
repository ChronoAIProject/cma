//! Bind each active binding to its retained aggregate and prior entries.

use super::state_rules::{channel_timestamp_order, channel_usage_window_order};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("active_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActiveChannelTimes {
    pub creation: Option<u64>,
    pub changed: Option<u64>,
    pub attached: Option<u64>,
    pub first: Option<Option<u64>>,
    pub last: Option<Option<u64>>,
    pub aggregate_first: Option<u64>,
    pub aggregate_last: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_channel_timeline_rule(times, result)))]
pub fn active_channel_timeline(times: ActiveChannelTimes) -> bool {
    channel_timestamp_order(times.creation, times.attached)
        && channel_timestamp_order(times.attached, times.changed)
        && channel_usage_window_order(times.first, times.last, times.attached, times.changed)
        && match times.first {
            Some(first) => channel_timestamp_order(times.aggregate_first, first),
            None => true,
        }
        && match times.last {
            Some(last) => channel_timestamp_order(last, times.aggregate_last),
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_channel_id_absent_rule(prior@, id, result)))]
pub fn active_channel_id_absent(prior: &[&str], id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prior.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] prior@[i])@ != id@,
        decreases prior.len() - index,
    ))]
    while index < prior.len() {
        if prior[index] == id {
            return false;
        }
        index += 1;
    }
    true
}
