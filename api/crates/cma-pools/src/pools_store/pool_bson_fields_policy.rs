//! Range and field identity for pool counters stored as BSON integers.

use cma_kit_mongo::integer::{signed_value, unsigned_value};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("pool_bson_fields_policy_spec.rs");

/// The first field that could not be encoded or decoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolBsonFieldError(pub &'static str);

/// Rule — Encode the exact unsigned value in a signed BSON integer or refuse the input field.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_signed_bson_field_rule(value, field, result),
))]
pub fn pool_signed_bson_field(value: u64, field: &'static str) -> Result<i64, PoolBsonFieldError> {
    signed_value(value).ok_or(PoolBsonFieldError(field))
}

/// Rule — Decode the exact nonnegative stored integer or refuse the input field.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_unsigned_bson_field_rule(value, field, result),
))]
pub fn pool_unsigned_bson_field(
    value: i64,
    field: &'static str,
) -> Result<u64, PoolBsonFieldError> {
    unsigned_value(value).ok_or(PoolBsonFieldError(field))
}
