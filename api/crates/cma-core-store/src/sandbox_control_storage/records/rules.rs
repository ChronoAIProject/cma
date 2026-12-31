#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexValue<'a> {
    Text(&'a str),
    Signed(i64),
    Flag(bool),
    Unusable,
}

/// Compare the exact indexed copy, excluding the separately validated embedded record.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures control_index_agrees_rule(key, observed, expected, agrees)))]
pub fn control_index_agrees(key: &str, observed: IndexValue<'_>, expected: IndexValue<'_>) -> bool {
    if key == "record" {
        return true;
    }
    match (observed, expected) {
        (IndexValue::Text(left), IndexValue::Text(right)) => left == right,
        (IndexValue::Signed(left), IndexValue::Signed(right)) => left == right,
        (IndexValue::Flag(left), IndexValue::Flag(right)) => left == right,
        _ => false,
    }
}
