//! Compare the retained state fields without altering their original spelling or order.

use super::ownership_rules::{exact_channel_binding, ChannelBindingIdentity};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("state_equality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChannelActiveEntry<'a> {
    pub reference: ChannelBindingIdentity<'a>,
    pub attached_at: &'a str,
    pub first_used_at: Option<&'a str>,
    pub last_used_at: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChannelStateFields<'a> {
    pub schema_version: u16,
    pub revision: u64,
    pub active: &'a [ChannelActiveEntry<'a>],
    pub first_used_at: Option<&'a str>,
    pub last_used_at: Option<&'a str>,
    pub last_changed_at: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_channel_timestamp_rule(left, right, result)))]
pub fn same_optional_stamp(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_active_channel_rule(left, right, result)))]
pub fn same_active_channel(left: &ChannelActiveEntry<'_>, right: &ChannelActiveEntry<'_>) -> bool {
    exact_channel_binding(left.reference, right.reference)
        && left.attached_at == right.attached_at
        && same_optional_stamp(left.first_used_at, right.first_used_at)
        && same_optional_stamp(left.last_used_at, right.last_used_at)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_channel_state_fields_rule(left, right, result)))]
pub fn same_channel_state(left: ChannelStateFields<'_>, right: ChannelStateFields<'_>) -> bool {
    if left.schema_version != right.schema_version
        || left.revision != right.revision
        || !same_optional_stamp(left.first_used_at, right.first_used_at)
        || !same_optional_stamp(left.last_used_at, right.last_used_at)
        || !same_optional_stamp(left.last_changed_at, right.last_changed_at)
        || left.active.len() != right.active.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.active.len(), left.active.len() == right.active.len(),
            same_channel_header(left, right),
            forall |i: int| 0 <= i < index ==> same_channel_entry(#[trigger] &left.active@[i], &right.active@[i]),
        decreases left.active.len() - index,
    ))]
    while index < left.active.len() {
        if !same_active_channel(&left.active[index], &right.active[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelEventFields<'a> {
    pub operation: &'a str,
    pub fingerprint: &'a str,
    pub at: &'a str,
    pub detached_at: Option<&'a str>,
    pub predecessor: Option<ChannelBindingIdentity<'a>>,
}

// Rule — Match the exact immutable event key, fingerprint, times and optional predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_channel_event_fields_rule(left, right, result)))]
pub fn same_channel_event_fields(left: ChannelEventFields<'_>, right: ChannelEventFields<'_>) -> bool {
    left.operation == right.operation
        && left.fingerprint == right.fingerprint
        && left.at == right.at
        && same_optional_stamp(left.detached_at, right.detached_at)
        && match (left.predecessor, right.predecessor) {
            (Some(a), Some(b)) => exact_channel_binding(a, b),
            (None, None) => true,
            _ => false,
        }
}
