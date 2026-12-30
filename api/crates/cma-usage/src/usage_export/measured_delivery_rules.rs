use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_delivery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_cursor_rule(after, result)))]
pub fn delivery_cursor(after: &str) -> Option<&str> {
    if matches!(compare_utf8(after, ""), Equal) {
        None
    } else {
        Some(after)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_delivery_fields_rule(version, stream_valid, source_valid, result)
))]
pub fn measured_delivery_fields(
    version: Option<i64>,
    stream_valid: bool,
    source_valid: bool,
) -> bool {
    version == Some(1) && stream_valid && source_valid
}
