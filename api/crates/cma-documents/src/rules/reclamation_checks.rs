//! Decisions at the Document reclamation store boundary.

use super::{
    legacy_candidate, maturity_cutoff, require_generations, scan_position, verify_binding,
    DocumentError, ScanLane, SourceState,
};
use core::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reclamation_checks_spec.rs");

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

/// Rule — Read terminal history only for a published authority with no active document.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_lookup_result(state, active, result)))]
pub fn terminal_lookup(state: SourceState, active: bool) -> bool {
    matches!(state, SourceState::Published) && !active
}

/// Rule — Resume with a typed field or its absence, refusing malformed storage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_field_result(field, result)))]
pub fn cursor_field<T>(field: DecodedField<T>) -> Result<Option<T>, DocumentError> {
    match field {
        DecodedField::Missing => Ok(None),
        DecodedField::Malformed => Err(DocumentError::Corrupt),
        DecodedField::Value(value) => Ok(Some(value)),
    }
}

/// Rule — A namespace becomes mature at the inclusive one-hour boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures namespace_mature_result(bound, now, result)))]
pub fn namespace_mature(bound: i64, now: i64) -> bool {
    bound <= maturity_cutoff(now)
}

/// Rule — Stay in cooldown strictly before retry time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures before_retry_result(order, result)))]
pub fn before_retry(order: Ordering) -> bool {
    matches!(order, Ordering::Less)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReclamationAttemptPlan {
    pub attempts: [u32; 5],
    pub exhausted: DocumentError,
}

/// Rule — Reclamation gets five transaction attempts and reports Unavailable after exhaustion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_attempt_plan_result(result)))]
pub fn reclamation_attempt_plan() -> ReclamationAttemptPlan {
    ReclamationAttemptPlan {
        attempts: [0, 1, 2, 3, 4],
        exhausted: DocumentError::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteFailure {
    Driver { confirmed_retry: bool },
    Domain(DocumentError),
}

/// Rule — Retry only a confirmed driver retry and retain domain refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_failure_result(failure, result)))]
pub fn write_failure(failure: WriteFailure) -> Result<(), DocumentError> {
    match failure {
        WriteFailure::Driver {
            confirmed_retry: true,
        } => Ok(()),
        WriteFailure::Driver {
            confirmed_retry: false,
        } => Err(DocumentError::Unavailable),
        WriteFailure::Domain(error) => Err(error),
    }
}

/// Rule — A required or already bound installation needs the observed installation and the exact requested namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_namespace_result(required, installed, bound, namespace, result)))]
pub fn binding_namespace<T: Copy>(
    required: bool,
    installed: Option<T>,
    bound: bool,
    namespace: Option<&str>,
) -> Result<Option<(T, &str)>, DocumentError> {
    if verify_binding(required, installed.is_some(), bound)? {
        let binding = installed.ok_or(DocumentError::Unavailable)?;
        let name = namespace.ok_or(DocumentError::Unavailable)?;
        Ok(Some((binding, name)))
    } else {
        Ok(None)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CursorKey {
    Missing,
    Null,
    Text(String),
    Other,
}

/// Rule — A cursor uses the selected lane and requires enabled generations before interpreting retained coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_cursor_result(lane, generations, key, serial, result)))]
pub fn reclamation_cursor(
    lane: ScanLane,
    generations: Result<bool, DocumentError>,
    key: CursorKey,
    serial: DecodedField<i64>,
) -> Result<(Option<String>, u64), DocumentError> {
    require_generations(generations?)?;
    let key = match key {
        CursorKey::Missing | CursorKey::Null => None,
        CursorKey::Text(key) => Some(key),
        CursorKey::Other => return Err(DocumentError::Corrupt),
    };
    scan_position(lane, key, cursor_field(serial)?)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReclamationEffectPage {
    pub lane: ScanLane,
    pub limit: i64,
}

/// Rule — Ready effect passes scan the effect lane with four claims.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_effect_page_result(ready, result)))]
pub fn reclamation_effect_page(
    ready: Result<bool, DocumentError>,
) -> Result<Option<ReclamationEffectPage>, DocumentError> {
    if ready? {
        Ok(Some(ReclamationEffectPage {
            lane: ScanLane::Effect,
            limit: 4,
        }))
    } else {
        Ok(None)
    }
}

/// Rule — Keep the last recorded key and stop the page only before the retry clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclamation_effect_entry_result(key, recorded, retry_order, result)))]
pub fn reclamation_effect_entry<K>(
    key: K,
    recorded: Result<(), DocumentError>,
    retry_order: Ordering,
) -> Result<(K, bool), DocumentError> {
    super::reclamation_effect_progress(key, recorded, before_retry(retry_order))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct LegacyClaim {
    pub marker_present: bool,
    pub mature_before: i64,
}

/// Rule — An unchanged legacy marker is eligible only after the bound inventory matures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_reclamation_claim_result(unchanged, marker, bound, now, result)))]
pub fn legacy_reclamation_claim(
    unchanged: bool,
    marker: Option<bool>,
    bound: i64,
    now: i64,
) -> Result<Option<LegacyClaim>, DocumentError> {
    if !unchanged {
        return Ok(None);
    }
    let cutoff = maturity_cutoff(now);
    if legacy_candidate(marker, bound <= cutoff)? {
        Ok(Some(LegacyClaim {
            marker_present: marker.is_some(),
            mature_before: cutoff,
        }))
    } else {
        Ok(None)
    }
}
