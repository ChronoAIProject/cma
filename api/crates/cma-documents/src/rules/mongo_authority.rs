//! Source custody, authority selectors and scan boundaries for the ledger.

use super::{
    state_tag, Authority, DocumentError, DocumentSourceReservation, ScanLane, SourceState,
};
use core::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodedField<T> {
    Missing,
    Malformed,
    Value(T),
}

/// Rule — Preserve a typed field. With no typed value, presence means malformed and absence means missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_field_result(present, value, result)))]
pub fn decoded_field<T>(present: bool, value: Option<T>) -> DecodedField<T> {
    match value {
        Some(value) => DecodedField::Value(value),
        None if present => DecodedField::Malformed,
        None => DecodedField::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeaseFields<'a> {
    pub holder: &'a str,
    pub until: i64,
}

/// Rule — A lease is absent only when both fields are missing. A present lease requires both typed fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_lease_result(holder, until, result)))]
pub fn authority_lease(
    holder: DecodedField<&str>,
    until: DecodedField<i64>,
) -> Result<Option<LeaseFields<'_>>, DocumentError> {
    match (holder, until) {
        (DecodedField::Missing, DecodedField::Missing) => Ok(None),
        (DecodedField::Value(holder), DecodedField::Value(until)) => {
            Ok(Some(LeaseFields { holder, until }))
        }
        _ => Err(DocumentError::Corrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthorityKey<'a> {
    pub prefix: &'static str,
    pub owner: &'a str,
    pub document: &'a str,
    pub sha256: &'a str,
}

/// Rule — A source authority and its accounting marker use the same exact owner, document and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_key_result(source, result)))]
pub fn authority_key(source: &DocumentSourceReservation) -> AuthorityKey<'_> {
    AuthorityKey {
        prefix: "source_commit",
        owner: source.owner_hash.as_str(),
        document: source.document_id.as_str(),
        sha256: source.sha256.as_str(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthorityCondition<'a> {
    pub key: AuthorityKey<'a>,
    pub schema: i64,
    pub version: i64,
    pub state: &'static str,
    pub generation: i64,
    pub reservation: &'a str,
    pub fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUTHORITY_VERSION: i64 = 1;

/// Rule — A current authority write must compare every retained identity and custody field in the selector.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_condition_result(authority, result)))]
pub fn authority_condition(authority: &Authority) -> AuthorityCondition<'_> {
    AuthorityCondition {
        key: authority_key(&authority.source),
        schema: 1,
        version: AUTHORITY_VERSION,
        state: state_tag(authority.state),
        generation: authority.generation as i64,
        reservation: authority.reservation.as_str(),
        fence: authority.fence as i64,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyCondition<'a> {
    pub key: AuthorityKey<'a>,
    pub schema: i64,
    pub version_exists: bool,
}

/// Rule — Legacy upgrade must compare the exact key and schema and require absence of a current authority version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_condition_result(source, result)))]
pub fn legacy_condition(source: &DocumentSourceReservation) -> LegacyCondition<'_> {
    LegacyCondition {
        key: authority_key(source),
        schema: 1,
        version_exists: false,
    }
}

/// Rule — Only a published source with no live Document needs a terminal-obligation read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_lookup_result(state, active, result)))]
pub fn terminal_lookup(state: SourceState, active: bool) -> bool {
    matches!(state, SourceState::Published) && !active
}

/// Rule — A cursor needs enabled generations and may supply an absent or decoded value.
/// A malformed retained key or serial is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_field_result(field, result)))]
pub fn cursor_field<T>(field: DecodedField<T>) -> Result<Option<T>, DocumentError> {
    match field {
        DecodedField::Missing => Ok(None),
        DecodedField::Malformed => Err(DocumentError::Corrupt),
        DecodedField::Value(value) => Ok(Some(value)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepairResolution<'a, Key> {
    pub lane: ScanLane,
    pub keys: &'a [Key],
    pub exclusive_millis: i64,
    pub age_operator: &'static str,
}

/// Rule — Resolve exactly the requested lane and keys, and only observations strictly older than the sampled time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repair_resolution_result(lane, keys, now, result)))]
pub fn repair_resolution<Key>(
    lane: ScanLane,
    keys: &[Key],
    now: i64,
) -> Option<RepairResolution<'_, Key>> {
    if keys.is_empty() {
        None
    } else {
        Some(RepairResolution {
            lane,
            keys,
            exclusive_millis: now,
            age_operator: "$lt",
        })
    }
}

/// Rule — An inventory bound exactly at the cutoff is mature.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures namespace_mature_result(bound, cutoff, result)))]
pub fn namespace_mature(bound: i64, cutoff: i64) -> bool {
    bound <= cutoff
}

/// Rule — Stop before the retry instant. Equality permits work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures before_retry_result(order, result)))]
pub fn before_retry(order: Ordering) -> bool {
    matches!(order, Ordering::Less)
}
