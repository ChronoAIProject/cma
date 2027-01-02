//! Validate retained desktop lease shape and its two clock observations.

use cma_types::{nonblank, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservedVersion {
    Missing,
    Integer(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeaseShape {
    Legacy,
    Exclusive,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEASE_ROWS: i64 = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_V1_FIELD_COUNT: i32 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SESSION_ID_BYTES: usize = 128;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedAuthority<'a> {
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub epoch: u64,
    pub issued: i64,
    pub expires: i64,
}

/// Require all five stored fields. An explicit null boot is distinct from a missing field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_lease_authority_rule(runtime, boot, epoch, issued, expires, result)))]
pub fn desktop_lease_authority<'a>(
    runtime: Option<&'a str>,
    boot: Option<Option<&'a str>>,
    epoch: Option<i64>,
    issued: Option<i64>,
    expires: Option<i64>,
) -> Option<RetainedAuthority<'a>> {
    let epoch = epoch?;
    if epoch < 0 {
        return None;
    }
    Some(RetainedAuthority {
        runtime: runtime?,
        boot: boot?,
        epoch: epoch as u64,
        issued: issued?,
        expires: expires?,
    })
}

/// Match the requested parent before using a bounded, nonblank session identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_identity_rule(expected, parent, session, valid)))]
pub fn desktop_lease_identity(expected: &str, parent: Option<&str>, session: Option<&str>) -> bool {
    match (parent, session) {
        (Some(parent), Some(session)) => {
            parent == expected
                && session.as_bytes().len() <= MAX_SESSION_ID_BYTES
                && nonblank(session)
        }
        _ => false,
    }
}

/// Advance only when the newly fetched row is within the complete-evidence bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_scan_row_rule(seen, result)))]
pub fn desktop_scan_row(seen: i64) -> Option<i64> {
    if seen < MAX_LEASE_ROWS {
        Some(seen + 1)
    } else {
        None
    }
}

/// Only a current version can carry any exclusive fields. Unversioned rows
/// have exactly three stored fields.
#[cfg_attr(verus_keep_ghost, verus_spec(shape => ensures desktop_lease_shape_rule(version, current, stored_fields, exclusive, shape)))]
pub fn desktop_lease_shape(
    version: ObservedVersion,
    current: i64,
    stored_fields: Option<i32>,
    exclusive: bool,
) -> LeaseShape {
    match version {
        ObservedVersion::Integer(version) if version == current => {
            if exclusive {
                LeaseShape::Exclusive
            } else {
                LeaseShape::Legacy
            }
        }
        ObservedVersion::Missing if !exclusive && stored_fields == Some(LEGACY_V1_FIELD_COUNT) => {
            LeaseShape::Legacy
        }
        _ => LeaseShape::Invalid,
    }
}

// Rule — Any current lease field changes the shape selected for the retained row.
#[cfg_attr(verus_keep_ghost, verus_spec(shape => ensures desktop_lease_shape_from_fields_rule(version, current, stored_fields, fields@, shape)))]
pub fn desktop_lease_shape_from_fields(
    version: ObservedVersion,
    current: i64,
    stored_fields: Option<i32>,
    fields: &[bool],
) -> LeaseShape {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] fields@[i],
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        if fields[index] {
            return desktop_lease_shape(version, current, stored_fields, true);
        }
        index += 1;
    }
    desktop_lease_shape(version, current, stored_fields, false)
}

/// Confirm that the lease has expired according to both clocks. An exclusive
/// lease must agree with the serialized expiry and cannot start in MongoDB's future.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_lease_expiry_rule(expiry, observed_at, database_now, authority, result)))]
pub fn desktop_lease_expiry(
    expiry: i64,
    observed_at: i64,
    database_now: i64,
    authority: Option<(i64, i64)>,
) -> Option<bool> {
    if let Some((issued_at, expires_at)) = authority {
        if expiry != expires_at || issued_at > database_now {
            return None;
        }
    }
    Some(expiry <= observed_at && expiry <= database_now)
}

/// Convert the parsed whole seconds to signed MongoDB milliseconds when representable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_lease_milliseconds_rule(seconds, result)))]
pub fn desktop_lease_milliseconds(seconds: u64) -> Option<i64> {
    if seconds > i64::MAX as u64 / 1000 {
        return None;
    }
    Some((seconds * 1000) as i64)
}

/// Only the absence of a refusal clears the Desktop lease evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures desktop_lease_clear_rule(refusal, clear)))]
pub fn desktop_lease_clear<T>(refusal: Option<T>) -> bool {
    refusal.is_none()
}

/// Convert a valid whole-second UTC stamp into the exact signed evidence clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_evidence_clock_rule(stamp, result)))]
pub fn desktop_evidence_clock(stamp: &str) -> Option<i64> {
    desktop_lease_milliseconds(seconds_from_rfc3339(stamp)?)
}

/// Qualify the clock before observing whether the requested Sandbox has a local session.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires desktop_query_session_answer(clock, local_session),
    ensures desktop_query_readiness_rule(clock, local_session, invalid_clock, open_session, result)
))]
pub fn desktop_query_readiness<E>(
    clock: Option<i64>,
    local_session: impl FnOnce() -> bool,
    invalid_clock: E,
    open_session: E,
) -> Result<i64, E> {
    let now = clock.ok_or(invalid_clock)?;
    if local_session() {
        Err(open_session)
    } else {
        Ok(now)
    }
}

/// Continue only past an expired row. A live or unclear row keeps its original refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_row_refusal_rule(expired, live, unclear, result)))]
pub fn desktop_row_refusal<E>(expired: Option<bool>, live: E, unclear: E) -> Option<E> {
    match expired {
        Some(true) => None,
        Some(false) => Some(live),
        None => Some(unclear),
    }
}
