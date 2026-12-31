#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Forward successful BSON unchanged. Render only the original serialization error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires record_error_renderer_ready(serialized, render), ensures record_serialization_result(serialized, render, result)))]
pub fn finish_record_serialization<T, E>(
    serialized: Result<T, E>,
    render: impl FnOnce(E) -> String,
) -> Result<T, String> {
    match serialized {
        Ok(value) => Ok(value),
        Err(error) => Err(render(error)),
    }
}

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

/// Why a stored document is not decoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecordRefusal<E> {
    Version(E),
    MissingRecord,
}

/// The version is checked first. A document without its aggregate record never reaches the decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_record_rule(version, record, result)))]
pub fn stored_record<T, E>(
    version: Result<(), E>,
    record: Option<T>,
) -> Result<T, RecordRefusal<E>> {
    match (version, record) {
        (Err(error), _) => Err(RecordRefusal::Version(error)),
        (Ok(()), None) => Err(RecordRefusal::MissingRecord),
        (Ok(()), Some(record)) => Ok(record),
    }
}
