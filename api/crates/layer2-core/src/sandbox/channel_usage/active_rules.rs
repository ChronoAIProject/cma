//! Bind each active binding to its retained aggregate and prior entries.

use super::ownership_rules::ChannelBindingIdentity;
use super::state_rules::{channel_timestamp_order, channel_usage_window_order, MAX_ACTIVE_CHANNEL_BINDINGS};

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

// Rule — An insertion leaves room for one more binding and has no live owner of the same bridge partition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_insertion_rule(active@, incoming, result)))]
pub fn channel_insertion(
    active: &[ChannelBindingIdentity<'_>],
    incoming: ChannelBindingIdentity<'_>,
) -> ChannelInsertion {
    if active.len() >= MAX_ACTIVE_CHANNEL_BINDINGS {
        return ChannelInsertion::Full;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= active.len(), active.len() < MAX_ACTIVE_CHANNEL_BINDINGS,
            forall |i: int| 0 <= i < index ==> !same_channel_partition(#[trigger] active@[i], incoming),
        decreases active.len() - index,
    ))]
    while index < active.len() {
        let binding = active[index];
        if binding.bridge == incoming.bridge && binding.partition == incoming.partition {
            return ChannelInsertion::Occupied;
        }
        index += 1;
    }
    ChannelInsertion::Available
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChannelInsertion {
    Full,
    Occupied,
    Available,
}
