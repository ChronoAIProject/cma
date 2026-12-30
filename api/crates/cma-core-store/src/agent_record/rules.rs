#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredNumber {
    Missing,
    Null,
    Signed(i64),
    Other,
}

// Historical rows may omit the shard. This only validates a retained row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_shard_projection(stored, bucket, valid)))]
pub fn shard_matches(stored: StoredNumber, bucket: u16) -> bool {
    match stored {
        StoredNumber::Missing => true,
        StoredNumber::Signed(value) => value == bucket as i64,
        _ => false,
    }
}

// A settled lease mirrors its absent fence as explicit BSON null.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_signed_mirror(stored, expected, valid)))]
pub fn signed_mirror_matches(stored: StoredNumber, expected: Option<i64>) -> bool {
    match (stored, expected) {
        (StoredNumber::Null, None) => true,
        (StoredNumber::Signed(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}
