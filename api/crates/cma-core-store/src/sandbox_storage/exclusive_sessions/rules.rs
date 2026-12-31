use std::cmp::Ordering;

use cma_types::{content_digest::order::compare, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Preserve the legacy signed BSON representation of all epoch bits.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures exclusive_epoch_bson_rule(epoch, stored)))]
pub fn exclusive_epoch_bson(epoch: u64) -> i64 {
    if epoch <= i64::MAX as u64 {
        epoch as i64
    } else {
        i64::MIN + (epoch - (i64::MAX as u64 + 1)) as i64
    }
}

/// Keep the existing epoch floor before formatting the lease clock.
#[cfg_attr(verus_keep_ghost, verus_spec(clamped => ensures exclusive_stamp_millis_rule(millis, clamped)))]
pub fn exclusive_stamp_millis(millis: i64) -> u64 {
    if millis <= 0 {
        0
    } else {
        millis as u64
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentFence {
    Advance,
    Keep(i64),
}

/// Initial admission advances the parent epoch. Renewal requires the exact previous epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures exclusive_parent_fence_rule(previous, fence)))]
pub fn exclusive_parent_fence(previous: Option<u64>) -> ParentFence {
    match previous {
        None => ParentFence::Advance,
        Some(epoch) => ParentFence::Keep(exclusive_epoch_bson(epoch)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExclusiveParentError<E> {
    Driver(E),
    Missing,
}

/// Only an updated parent supplies the clock and epoch. Preserve lookup failures exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exclusive_parent_result_rule(observed, result)))]
pub fn exclusive_parent_result<T, E>(
    observed: Result<Option<T>, E>,
) -> Result<T, ExclusiveParentError<E>> {
    match observed {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(ExclusiveParentError::Missing),
        Err(error) => Err(ExclusiveParentError::Driver(error)),
    }
}

/// Read a signed BSON long, preserving zero for validation of the full authority.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures exclusive_observed_epoch_rule(stored, epoch)))]
pub fn exclusive_observed_epoch(stored: Option<i64>) -> Option<u64> {
    match stored {
        Some(value) if value >= 0 => Some(value as u64),
        _ => None,
    }
}

/// Renewal must match exactly one retained lease.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures exclusive_renewal_rule(matched, confirmed)))]
pub fn exclusive_renewal(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExclusiveAdmission {
    Inserted,
    InspectRetained,
    Unavailable,
}

/// The original upsert ID confirms insertion, otherwise inspect only an untouched match.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures exclusive_admission_rule(session, upsert, matched, modified, result)
))]
pub fn exclusive_admission(
    session: &str,
    upsert: Option<Option<&str>>,
    matched: u64,
    modified: u64,
) -> ExclusiveAdmission {
    match upsert {
        Some(Some(id)) if id == session => ExclusiveAdmission::Inserted,
        None if matched == 1 && modified == 0 => ExclusiveAdmission::InspectRetained,
        _ => ExclusiveAdmission::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExclusiveReclaim {
    Unknown,
    Live,
    Expired,
}

/// A retained lease is reclaimable only when its date parses and its stored text is at most now.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exclusive_retained_reclaim_rule(expiry, now, result)))]
pub fn exclusive_retained_reclaim(expiry: &str, now: &[u8]) -> ExclusiveReclaim {
    if seconds_from_rfc3339(expiry).is_none() {
        return ExclusiveReclaim::Unknown;
    }
    if matches!(compare(expiry.as_bytes(), now), Ordering::Greater) {
        ExclusiveReclaim::Live
    } else {
        ExclusiveReclaim::Expired
    }
}

/// Reclaim only when the latest retained row supplied a valid nonfuture expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exclusive_retained_row_rule(expiry, now, result)))]
pub fn exclusive_retained_row(expiry: Option<&str>, now: &[u8]) -> ExclusiveReclaim {
    match expiry {
        Some(expiry) => exclusive_retained_reclaim(expiry, now),
        None => ExclusiveReclaim::Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExclusiveAuthorityFilter<'a> {
    pub session: (&'static str, &'a str),
    pub sandbox: (&'static str, &'a str),
    pub schema: (&'static str, i64),
    pub epoch: (&'static str, i64),
    pub runtime: (&'static str, &'a str),
    pub boot: (&'static str, Option<&'a str>),
}

/// Match every field of the supplied authority before renewing or releasing a lease.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures exclusive_authority_filter_rule(session, sandbox, schema, epoch, runtime, boot, plan)))]
pub fn exclusive_authority_filter<'a>(
    session: &'a str,
    sandbox: &'a str,
    schema: i64,
    epoch: u64,
    runtime: &'a str,
    boot: Option<&'a str>,
) -> ExclusiveAuthorityFilter<'a> {
    ExclusiveAuthorityFilter {
        session: ("_id", session),
        sandbox: ("sandbox_id", sandbox),
        schema: ("document_schema_version", schema),
        epoch: ("epoch", exclusive_epoch_bson(epoch)),
        runtime: ("runtime_id", runtime),
        boot: ("boot_id", boot),
    }
}

/// A completed exact delete is idempotent; only a driver error uses the original refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires observed.is_err() ==> unavailable.requires(()),
    ensures exclusive_release_result_rule(observed, unavailable, result)
))]
pub fn exclusive_release_result<T, E, R>(
    observed: Result<T, E>,
    unavailable: impl FnOnce() -> R,
) -> Result<(), R> {
    match observed {
        Ok(_) => Ok(()),
        Err(_) => Err(unavailable()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExclusiveParentWrite<'a, T> {
    pub parent: (&'static str, &'a str),
    pub status: (&'static str, &'static str),
    pub schema: (&'static str, i64),
    pub runtime: (&'static str, T),
    pub increment: &'static str,
    pub activity: (&'static str, i64),
    pub epoch: (&'static str, i32),
    pub fence: ParentFence,
    pub clock: (&'static str, &'static str),
}

/// Serialize Desktop custody on the exact Active parent and the original runtime binding.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures exclusive_parent_write_rule(sandbox, runtime, schema, previous, plan)))]
pub fn exclusive_parent_write<T>(
    sandbox: &str,
    runtime: T,
    schema: i64,
    previous: Option<u64>,
) -> ExclusiveParentWrite<'_, T> {
    ExclusiveParentWrite {
        parent: ("_id", sandbox),
        status: ("status", "active"),
        schema: ("document_schema_version", schema),
        runtime: ("record.runtime", runtime),
        increment: "$inc",
        activity: ("desktop_activity_fence", 1),
        epoch: ("desktop_session_epoch", 1),
        fence: exclusive_parent_fence(previous),
        clock: ("authority_now", "$$NOW"),
    }
}

/// Keep the original whole-second expiry and refuse out-of-range signed milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exclusive_expiry_clock_rule(issued_at_ms, result)))]
pub fn exclusive_expiry_clock(issued_at_ms: i64) -> Option<i64> {
    let seconds = issued_at_ms / 1000;
    seconds.checked_add(15)?.checked_mul(1000)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExclusiveClaimEvidenceError {
    Epoch,
    Clock,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ExclusiveClaimEvidence {
    pub epoch: u64,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExclusiveAuthorityFields<'a> {
    pub sandbox: &'a str,
    pub session: &'a str,
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub evidence: ExclusiveClaimEvidence,
}

/// Keep exactly the request's identities and the same parent row's claim evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures exclusive_authority_fields_rule(sandbox, session, runtime, boot, evidence, fields)))]
pub fn exclusive_authority_fields<'a>(
    sandbox: &'a str,
    session: &'a str,
    runtime: &'a str,
    boot: Option<&'a str>,
    evidence: ExclusiveClaimEvidence,
) -> ExclusiveAuthorityFields<'a> {
    ExclusiveAuthorityFields {
        sandbox,
        session,
        runtime,
        boot,
        evidence,
    }
}

/// Check the retained epoch before sampling the parent row's clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires (retained_epoch matches Some(value) && value >= 0) ==> clock.requires(()),
    ensures exclusive_claim_evidence_rule(retained_epoch, clock, result)
))]
pub fn exclusive_claim_evidence(
    retained_epoch: Option<i64>,
    clock: impl FnOnce() -> Option<i64>,
) -> Result<ExclusiveClaimEvidence, ExclusiveClaimEvidenceError> {
    let epoch =
        exclusive_observed_epoch(retained_epoch).ok_or(ExclusiveClaimEvidenceError::Epoch)?;
    let issued_at_ms = clock().ok_or(ExclusiveClaimEvidenceError::Clock)?;
    let expires_at_ms =
        exclusive_expiry_clock(issued_at_ms).ok_or(ExclusiveClaimEvidenceError::Clock)?;
    Ok(ExclusiveClaimEvidence {
        epoch,
        issued_at_ms,
        expires_at_ms,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExclusiveRenewalWrite<'a, T> {
    pub authority: T,
    pub previous_expiry: (&'static str, i64),
    pub live: (&'static str, &'static str, &'a str),
    pub set: &'static str,
    pub issued: (&'static str, i64),
    pub expires: (&'static str, i64),
    pub expiry_text: (&'static str, &'a str),
}

/// Renew only the exact live previous lease and update its original clock fields.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures exclusive_renewal_write_rule(authority, previous_expiry, now, issued, expires, expiry_text, plan)))]
pub fn exclusive_renewal_write<'a, T>(
    authority: T,
    previous_expiry: i64,
    now: &'a str,
    issued: i64,
    expires: i64,
    expiry_text: &'a str,
) -> ExclusiveRenewalWrite<'a, T> {
    ExclusiveRenewalWrite {
        authority,
        previous_expiry: ("expires_at_ms", previous_expiry),
        live: ("lease_expires_at", "$gt", now),
        set: "$set",
        issued: ("issued_at_ms", issued),
        expires: ("expires_at_ms", expires),
        expiry_text: ("lease_expires_at", expiry_text),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExclusiveFreshWrite<'a> {
    pub parent: (&'static str, &'a str),
    pub insert_only: &'static str,
    pub issued: (&'static str, i64),
    pub expires: (&'static str, i64),
    pub expiry_text: (&'static str, &'a str),
}

/// A fresh claim can insert only for the exact Sandbox and preserves all three clock fields.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures exclusive_fresh_write_rule(sandbox, issued, expires, expiry_text, plan)))]
pub fn exclusive_fresh_write<'a>(
    sandbox: &'a str,
    issued: i64,
    expires: i64,
    expiry_text: &'a str,
) -> ExclusiveFreshWrite<'a> {
    ExclusiveFreshWrite {
        parent: ("sandbox_id", sandbox),
        insert_only: "$setOnInsert",
        issued: ("issued_at_ms", issued),
        expires: ("expires_at_ms", expires),
        expiry_text: ("lease_expires_at", expiry_text),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExclusiveReclaimQuery<'a> {
    pub parent: (&'static str, &'a str),
    pub sort: (&'static str, i32),
    pub omit_id: (&'static str, i32),
    pub project_expiry: (&'static str, i32),
    pub through: (&'static str, &'static str, &'a str),
}

/// Inspect the latest lease of the same parent before reclaiming through the observed cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures exclusive_reclaim_query_rule(sandbox, now, plan)))]
pub fn exclusive_reclaim_query<'a>(sandbox: &'a str, now: &'a str) -> ExclusiveReclaimQuery<'a> {
    ExclusiveReclaimQuery {
        parent: ("sandbox_id", sandbox),
        sort: ("lease_expires_at", -1),
        omit_id: ("_id", 0),
        project_expiry: ("lease_expires_at", 1),
        through: ("lease_expires_at", "$lte", now),
    }
}
