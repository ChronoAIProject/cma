#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredRecordVersion<T> {
    Missing,
    Int32(i32),
    Int64(i64),
    Other(T),
}

/// An exact BSON integer version authorizes decode. Every refusal carries the observed input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_version_rule(observed, expected, result)))]
pub fn record_version<T>(
    observed: StoredRecordVersion<T>,
    expected: i64,
) -> Result<(), StoredRecordVersion<T>> {
    match observed {
        StoredRecordVersion::Int32(found) if found as i64 == expected => Ok(()),
        StoredRecordVersion::Int64(found) if found == expected => Ok(()),
        observed => Err(observed),
    }
}
