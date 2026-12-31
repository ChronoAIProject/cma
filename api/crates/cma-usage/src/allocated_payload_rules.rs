//! Exact arithmetic and resource bindings for the retained allocated usage payload.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_payload_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payload_millis_rule(seconds, result)))]
pub fn payload_millis(seconds: u64) -> Option<u64> {
    if seconds > i64::MAX as u64 / 1000 {
        return None;
    }
    Some(seconds * 1000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payload_sequence_rule(previous, cutoff, now, result)))]
pub fn payload_sequence(previous: u64, cutoff: u64, now: u64) -> Option<u64> {
    if now < cutoff || previous >= i64::MAX as u64 {
        return None;
    }
    Some(previous + 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payload_missing_range_rule(tracking_start, capture_start, result)))]
pub fn payload_missing_range(tracking_start: u64, capture_start: u64) -> Option<(u64, u64)> {
    if tracking_start < capture_start {
        Some((tracking_start, capture_start))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payload_fact_count_rule(facts, ids, result)))]
pub fn payload_fact_count(facts: usize, ids: usize) -> usize {
    if facts < ids { facts } else { ids }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PayloadIdInputs<'a> {
    pub opening: (&'a str, &'a str, u64),
    pub usage: (&'a str, &'a str, u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    payload_id_inputs_rule(stream, epoch, first_revision, transaction, revision, result),
))]
pub fn payload_id_inputs<'a>(
    stream: &'a str,
    epoch: &'a str,
    first_revision: u64,
    transaction: &'a str,
    revision: u64,
) -> PayloadIdInputs<'a> {
    PayloadIdInputs {
        opening: (stream, epoch, first_revision),
        usage: (stream, transaction, revision),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payload_fact_order_rule(left@, right@, result)))]
pub fn payload_fact_order(left: &[u8], right: &[u8]) -> Ordering {
    let common = payload_fact_count(left.len(), right.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= common, common <= left.len(), common <= right.len(),
            common == left.len() || common == right.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases common - index,
    ))]
    while index < common {
        if left[index] < right[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(left@.take(index as int) =~= right@.take(index as int));
                assert(payload_before_at(left@, right@, index as int));
            }
            return Ordering::Less;
        }
        if left[index] > right[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(left@.take(index as int) =~= right@.take(index as int));
                assert(payload_before_at(right@, left@, index as int));
            }
            return Ordering::Greater;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(left@.take(index as int) =~= right@.take(index as int));
    }
    if left.len() < right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(payload_before_at(left@, right@, index as int)); }
        Ordering::Less
    } else if left.len() > right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(payload_before_at(right@, left@, index as int)); }
        Ordering::Greater
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(left@ =~= right@); }
        Ordering::Equal
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PayloadResourceFields<'a> {
    pub runtime_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub home_id: Option<&'a str>,
    pub home_generation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PayloadBindings<'a> {
    pub runtime: Option<(&'a str, u64)>,
    pub home: Option<(&'a str, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures payload_bindings_rule(running, disk_gib, fields, result)))]
pub fn payload_bindings<'a>(
    running: bool,
    disk_gib: u32,
    fields: &PayloadResourceFields<'a>,
) -> Option<PayloadBindings<'a>> {
    let runtime = match (fields.runtime_id, fields.runtime_generation) {
        (Some(id), Some(generation)) => Some((id, generation)),
        _ => None,
    };
    let home = match (fields.home_id, fields.home_generation) {
        (Some(id), Some(generation)) => Some((id, generation)),
        _ => None,
    };
    if (running && runtime.is_none()) || (disk_gib > 0 && home.is_none()) {
        return None;
    }
    Some(PayloadBindings { runtime, home })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const BILLING_UUID_TAGS: u128 = (15u128 << 76) | (3u128 << 62);

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures billing_uuid_value_rule(key_prefix, result)))]
pub fn billing_uuid_value(key_prefix: u128) -> u128 {
    let uuid = (key_prefix & !BILLING_UUID_TAGS) | (4u128 << 76) | (2u128 << 62);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((uuid >> 76) & 15u128 == 4u128
            && (uuid >> 62) & 3u128 == 2u128
            && (uuid ^ key_prefix) & !BILLING_UUID_TAGS == 0) by (bit_vector)
            requires uuid == (key_prefix & !((15u128 << 76) | (3u128 << 62))) | (4u128 << 76) | (2u128 << 62),
                BILLING_UUID_TAGS == (15u128 << 76) | (3u128 << 62),
        {};
    }
    uuid
}
