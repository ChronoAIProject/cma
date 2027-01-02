//! What one stored field says about its value.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The value of one stored field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredValue<T> {
    Absent,
    Present(T),
    /// Something is stored, but it is no value of this field.
    Malformed,
}

/// What a stored Null says about its field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredNull {
    /// The writer of the field stores Null for no value.
    IsAbsent,
    IsMalformed,
}

/// Rule — A stored value that cannot be read is never taken for a missing one.
#[cfg_attr(verus_keep_ghost, verus_spec(value =>
    ensures stored_value_rule(found, is_null, null, typed, value),
))]
pub fn stored_value<T>(
    found: bool,
    is_null: bool,
    null: StoredNull,
    typed: Option<T>,
) -> StoredValue<T> {
    match typed {
        _ if !found => StoredValue::Absent,
        Some(typed) => StoredValue::Present(typed),
        None if is_null && matches!(null, StoredNull::IsAbsent) => StoredValue::Absent,
        None => StoredValue::Malformed,
    }
}

/// Rule — A malformed value refuses, a missing one goes on as missing.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures readable_value_rule(value, malformed, read),
))]
pub fn readable<T, E>(value: StoredValue<T>, malformed: E) -> Result<Option<T>, E> {
    match value {
        StoredValue::Absent => Ok(None),
        StoredValue::Present(value) => Ok(Some(value)),
        StoredValue::Malformed => Err(malformed),
    }
}
