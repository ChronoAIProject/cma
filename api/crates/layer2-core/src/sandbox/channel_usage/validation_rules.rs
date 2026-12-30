//! Validate retained Channel binding references before a transition can use them.

use super::ownership_rules::ChannelBindingIdentity;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_channel_identifier_rule(value, result)))]
pub fn retained_channel_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=128).contains(&bytes.len())
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == retained_channel_id_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-' | b'.' | b':'),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_channel_reference_rule(reference, result)))]
pub fn retained_channel_reference(reference: ChannelBindingIdentity<'_>) -> bool {
    if !retained_channel_identifier(reference.binding)
        || !retained_channel_identifier(reference.bridge)
        || !retained_channel_identifier(reference.partition)
        || reference.generation == 0
        || reference.generation > i64::MAX as u64
    {
        return false;
    }
    match reference.previous {
        None => reference.generation == 1,
        Some(previous) => {
            reference.generation > 1
                && previous != reference.binding
                && retained_channel_identifier(previous)
        }
    }
}
