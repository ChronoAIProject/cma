#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Require an exact signed 64-bit BSON field before matching retained authority.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures sandbox_signed_field_rule(observed, expected, matches)))]
pub fn signed_field(observed: Option<i64>, expected: i64) -> bool {
    observed == Some(expected)
}
