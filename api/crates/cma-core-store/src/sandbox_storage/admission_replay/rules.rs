//! Admission replay queries and classification of observed rows.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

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
    requires
        candidate matches Ok(Some(row))
            ==> decode.requires(
                (row,)),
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

/// Read the expected event only when the durable replay is this attempt's Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures admission_replay_event_rule(replayed_id, created, event)))]
pub fn admission_replay_event<E>(replayed_id: &str, created: Option<(&str, E)>) -> Option<E> {
    match created {
        Some((id, event)) if id == replayed_id => Some(event),
        _ => None,
    }
}

/// Confirm a replay of this attempt from its exact stored event.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires stored matches Some(row) ==> same_event.requires((row, expected)),
    ensures admission_event_confirmation_rule(stored, expected, same_event, confirmed)
))]
pub fn confirm_admission_event<E>(
    stored: Option<&E>,
    expected: &E,
    same_event: impl FnOnce(&E, &E) -> bool,
) -> bool {
    match stored {
        Some(row) => same_event(row, expected),
        None => false,
    }
}

/// Without a durable replay, require both the original Sandbox and its event.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires
        stored_sandbox matches Some(row) ==> same_sandbox.requires((row, expected_sandbox)),
        stored_event matches Some(row) ==> same_event.requires((row, expected_event)),
    ensures admission_row_confirmation_rule(
        stored_sandbox, expected_sandbox, same_sandbox,
        stored_event, expected_event, same_event, confirmed,
    )
))]
pub fn confirm_admission_rows<S, E, SandboxEq, EventEq>(
    stored_sandbox: Option<&S>,
    expected_sandbox: &S,
    same_sandbox: SandboxEq,
    stored_event: Option<&E>,
    expected_event: &E,
    same_event: EventEq,
) -> bool
where
    SandboxEq: FnOnce(&S, &S) -> bool,
    EventEq: FnOnce(&E, &E) -> bool,
{
    match stored_sandbox {
        Some(row) if same_sandbox(row, expected_sandbox) => {
            confirm_admission_event(stored_event, expected_event, same_event)
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedRefillIdentity<'a> {
    pub operation_id: &'a str,
    pub reservation_id: &'a str,
    pub sandbox_id: &'a str,
}

/// Only a prepared hit from a lifecycle admission replenishes the lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_refill_identity_rule(operation_id, sandbox_id, outcome, result)))]
pub fn prepared_refill_identity<'a>(
    operation_id: Option<&'a str>,
    sandbox_id: &'a str,
    outcome: &str,
) -> Option<PreparedRefillIdentity<'a>> {
    let Some(operation_id) = operation_id else {
        return None;
    };
    if outcome != "hit" {
        return None;
    }
    Some(PreparedRefillIdentity {
        operation_id,
        reservation_id: sandbox_id,
        sandbox_id,
    })
}

/// Recognize the exact environment entry selecting the Machine lane.
#[cfg_attr(verus_keep_ghost, verus_spec(included => ensures prepared_machine_entry_rule(name, value, included)))]
pub fn prepared_machine_entry(name: &str, value: &str) -> bool {
    name == "CMA_MACHINE_INCLUDED" && value == "1"
}

/// Exhaust the failure budget before opening another transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures sandbox_admission_attempt_rule(failures, available)))]
pub fn sandbox_admission_attempt_available(failures: usize) -> bool {
    failures < 32
}

/// The original backoff starts at one millisecond and caps at 32 before jitter.
#[cfg_attr(verus_keep_ghost, verus_spec(millis => ensures sandbox_admission_retry_delay_rule(attempt, seed, millis)))]
pub fn sandbox_admission_retry_ms(attempt: usize, seed: u64) -> u64 {
    let base: u64 = match attempt {
        0 | 1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        5 => 16,
        _ => 32,
    };
    let jitter = seed & 31;
    proof! {
        reveal_with_fuel(pow, 6);
        assert(1 <= base <= 32);
        assert(jitter == seed % 32) by(bit_vector) requires jitter == seed & 31;
        assert(jitter < 32) by(bit_vector) requires jitter == seed & 31;
    }
    base + jitter
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredAdmissionName<T> {
    Missing,
    Null(T),
    Value(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredAdmissionFingerprint<'a> {
    Null,
    Text(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionMetadata<T, F> {
    Manual,
    Durable { name: T, fingerprint: F },
    Disagreement,
}

/// The durable name reaches the decoder only when the fingerprint has string type.
#[cfg_attr(verus_keep_ghost, verus_spec(readback => ensures stored_admission_metadata_rule(origin, name, fingerprint, readback)))]
pub fn stored_admission_metadata<'a, T>(
    origin: ReplayOrigin<'_>,
    name: StoredAdmissionName<T>,
    fingerprint: StoredAdmissionFingerprint<'a>,
) -> AdmissionMetadata<T, &'a str> {
    match (origin, name, fingerprint) {
        (ReplayOrigin::Manual, StoredAdmissionName::Null(_), StoredAdmissionFingerprint::Null) => {
            AdmissionMetadata::Manual
        }
        (
            ReplayOrigin::Trigger(_) | ReplayOrigin::Lifecycle(_),
            StoredAdmissionName::Null(name) | StoredAdmissionName::Value(name),
            StoredAdmissionFingerprint::Text(fingerprint),
        ) => AdmissionMetadata::Durable { name, fingerprint },
        _ => AdmissionMetadata::Disagreement,
    }
}

/// A stored Workspace Profile must have its own identity and match a supplied pin.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures admitted_workspace_profile_identity_rule(id, revision, reference, valid)))]
pub fn admitted_workspace_profile_identity(
    id: &str,
    revision: u32,
    reference: Option<(&str, u32)>,
) -> bool {
    if id.is_empty() || revision == 0 {
        return false;
    }
    match reference {
        Some((expected_id, expected_revision)) => {
            id == expected_id && revision == expected_revision
        }
        None => true,
    }
}

/// Accept a Workspace Profile only when the computed content digest is present and exact.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures admitted_workspace_profile_digest_rule(stored, computed, valid)))]
pub fn admitted_workspace_profile_digest(stored: &str, computed: Option<&str>) -> bool {
    match computed {
        Some(digest) => digest == stored,
        None => false,
    }
}
