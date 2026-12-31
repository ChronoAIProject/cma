//! Admission replay queries and classification of observed rows.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplayOrigin<'a> {
    Manual,
    Trigger(&'a str),
    Lifecycle(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayQuery<'a> {
    pub owner: &'a str,
    pub kind: &'static str,
    pub id: &'a str,
    pub either: &'static str,
    pub query_owner: &'static str,
    pub record_owner: &'static str,
    pub query_kind: &'static str,
    pub record_kind: &'static str,
    pub query_field: &'static str,
    pub record_field: &'static str,
}

/// Select both persisted representations of the requested owner and replay origin.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures origin_query_rule(owner, origin, query)))]
pub fn origin_query<'a>(owner: &'a str, origin: ReplayOrigin<'a>) -> Option<ReplayQuery<'a>> {
    let (kind, id, query_field, record_field) = match origin {
        ReplayOrigin::Manual => return None,
        ReplayOrigin::Trigger(id) => ("trigger", id, "origin_launch_id", "record.origin.launch_id"),
        ReplayOrigin::Lifecycle(id) => (
            "lifecycle",
            id,
            "origin_operation_id",
            "record.origin.operation_id",
        ),
    };
    Some(ReplayQuery {
        owner,
        kind,
        id,
        either: "$or",
        query_owner: "owner",
        record_owner: "record.owner",
        query_kind: "origin_type",
        record_kind: "record.origin.type",
        query_field,
        record_field,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AmbiguousOrigin;

/// Decode exactly one candidate and refuse ambiguous origins before decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate => ensures unique_candidate_rule(documents, candidate)))]
pub fn unique_candidate<T>(documents: &[T]) -> Result<Option<&T>, AmbiguousOrigin> {
    match documents.len() {
        0 => Ok(None),
        1 => Ok(Some(&documents[0])),
        _ => Err(AmbiguousOrigin),
    }
}

/// Return the original retained Sandbox only when the admission fingerprints agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_fingerprint_rule(stored, requested, sandbox, result)))]
pub fn replay_fingerprint<T>(stored: &str, requested: &str, sandbox: T) -> Option<T> {
    if stored == requested {
        Some(sandbox)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayDecodeError<E> {
    Ambiguous,
    Decode(E),
}

/// Decode only the selected row, preserving the decoder result verbatim.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match candidate {
        Ok(Some(row)) => decode.requires((row,)),
        _ => true,
    },
    ensures decode_unique_replay_rule(candidate, decode, result)
))]
pub fn decode_unique_replay<T, R, E>(
    candidate: Result<Option<T>, AmbiguousOrigin>,
    decode: impl FnOnce(T) -> Result<R, E>,
) -> Result<Option<R>, ReplayDecodeError<E>> {
    match candidate {
        Err(AmbiguousOrigin) => Err(ReplayDecodeError::Ambiguous),
        Ok(None) => Ok(None),
        Ok(Some(row)) => match decode(row) {
            Ok(replay) => Ok(Some(replay)),
            Err(error) => Err(ReplayDecodeError::Decode(error)),
        },
    }
}

/// Query the original filter and retain enough rows to detect an ambiguous origin.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures replay_lookup_plan_rule(filter, plan)))]
pub fn replay_lookup_plan<T>(filter: T) -> (T, i64) {
    (filter, 2)
}

/// An explicit replay lookup requires a durable origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_replay_filter_rule(filter, result)))]
pub fn required_replay_filter<T>(filter: Option<T>) -> Result<T, &'static str> {
    match filter {
        Some(filter) => Ok(filter),
        None => Err("manual origin has no replay identity"),
    }
}

/// A duplicate insert may have a retained winner. Other failures keep the driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires duplicate_key.requires((&error,)),
    ensures admission_insert_failure_rule(error, duplicate_key, result)
))]
pub fn admission_insert_failure<E>(
    error: E,
    duplicate_key: impl FnOnce(&E) -> bool,
) -> Result<(), E> {
    if duplicate_key(&error) {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionSettingsFailure<E> {
    Retry(E),
    Driver(E),
    Unreadable,
}

/// Retry a duplicate settings fence on the original driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires driver matches Some(error) ==> duplicate_key.requires((&error,)),
    ensures admission_settings_failure_rule(driver, duplicate_key, result)
))]
pub fn admission_settings_failure<E>(
    driver: Option<E>,
    duplicate_key: impl FnOnce(&E) -> bool,
) -> AdmissionSettingsFailure<E> {
    match driver {
        Some(error) if duplicate_key(&error) => AdmissionSettingsFailure::Retry(error),
        Some(error) => AdmissionSettingsFailure::Driver(error),
        None => AdmissionSettingsFailure::Unreadable,
    }
}
