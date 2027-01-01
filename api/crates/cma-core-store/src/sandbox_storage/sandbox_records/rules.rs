//! When a stored Sandbox row agrees with the Sandbox it holds, and which rows may be written.

use crate::rules::lower_hex_64;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One stored column that holds text or null. A missing column is neither.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TextColumn<'a> {
    Missing,
    Null,
    Text(&'a str),
    Other,
}

/// Rule — A column equals its optional text. A missing column equals nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures nullable_text_rule(stored, value, matches)))]
pub fn nullable_text_matches(stored: TextColumn<'_>, value: Option<&str>) -> bool {
    match value {
        Some(value) => matches!(stored, TextColumn::Text(text) if text == value),
        None => matches!(stored, TextColumn::Null),
    }
}

/// The columns that say which Sandbox a row is and where it came from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SandboxIdentity<T, N> {
    pub id: T,
    pub owner: T,
    pub name: T,
    pub status: T,
    pub origin_type: T,
    pub origin_launch: N,
    pub origin_operation: N,
    pub runtime_version: N,
}

/// Rule — The status, identity and origin columns equal the Sandbox. A missing origin operation counts as null.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures sandbox_identity_rule(stored, value, matches)))]
pub fn sandbox_identity_matches(
    stored: SandboxIdentity<Option<&str>, TextColumn<'_>>,
    value: SandboxIdentity<&str, Option<&str>>,
) -> bool {
    let origin_operation = match stored.origin_operation {
        TextColumn::Missing => TextColumn::Null,
        present => present,
    };
    matches!(stored.id, Some(id) if id == value.id)
        && matches!(stored.owner, Some(owner) if owner == value.owner)
        && matches!(stored.name, Some(name) if name == value.name)
        && matches!(stored.origin_type, Some(origin) if origin == value.origin_type)
        && nullable_text_matches(stored.origin_launch, value.origin_launch)
        && nullable_text_matches(origin_operation, value.origin_operation)
        && matches!(stored.status, Some(status) if status == value.status)
        && nullable_text_matches(stored.runtime_version, value.runtime_version)
}

/// The columns that change while a Sandbox lives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SandboxProgress<T, R, N> {
    pub updated_at: T,
    pub work_ready_at: T,
    pub revision: R,
    pub retired_at: N,
    pub purge_after: N,
    pub lease_expires_at: N,
}

/// Rule — The times, the revision and the lease end are present and equal to the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures sandbox_progress_rule(stored, value, matches)))]
pub fn sandbox_progress_matches(
    stored: SandboxProgress<Option<&str>, Option<i64>, TextColumn<'_>>,
    value: SandboxProgress<&str, i64, Option<&str>>,
) -> bool {
    matches!(stored.updated_at, Some(updated) if updated == value.updated_at)
        && matches!(stored.work_ready_at, Some(ready) if ready == value.work_ready_at)
        && stored.revision == Some(value.revision)
        && nullable_text_matches(stored.retired_at, value.retired_at)
        && nullable_text_matches(stored.purge_after, value.purge_after)
        && nullable_text_matches(stored.lease_expires_at, value.lease_expires_at)
}

/// Rule — A claimed Sandbox needs its work hint. An unclaimed one may still carry an old hint.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures work_hint_rule(stored, claimed, matches)))]
pub fn work_hint_matches(stored: Option<bool>, claimed: bool) -> bool {
    match stored {
        Some(hint) => hint || !claimed,
        None => false,
    }
}

/// Rule — Only a present ordinary-work lease sets the work hint and supplies its own expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(columns => ensures sandbox_work_columns_rule(lease_expiry, columns)))]
pub fn sandbox_work_columns<T: Copy>(lease_expiry: Option<T>) -> (bool, Option<T>) {
    (lease_expiry.is_some(), lease_expiry)
}

/// A Sandbox row is read only when its identity, generation, progress and work hint agree with the record.
/// A row of another Sandbox is refused before its generation is read.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    requires sandbox_generation_answers(identity, generation),
    ensures sandbox_row_rule(identity, generation, progress, hint, agrees),
))]
pub fn sandbox_row_agrees<E, F: FnOnce() -> Result<bool, E>>(
    identity: bool,
    generation: F,
    progress: bool,
    hint: bool,
) -> Result<bool, E> {
    if !identity {
        return Ok(false);
    }
    match generation() {
        Ok(true) => Ok(progress && hint),
        refused => refused,
    }
}

/// An admitted Workspace profile counts only as the named revision, with valid content and the digest of that content.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures admitted_profile_rule(named, valid, digest, agrees)))]
pub fn admitted_profile_agrees(named: bool, valid: bool, digest: bool) -> bool {
    named && valid && digest
}

// The byte slice supplies Verus with a length that fits in usize.
/// Rule — An origin key has visible text, at most 128 bytes and no control character.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures origin_key_rule(key@, admitted)))]
pub fn origin_key_admitted(key: &str) -> bool {
    let has_control = key.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == control_character(c)))]
        |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
    );
    nonblank(key) && key.as_bytes().len() <= 128 && !has_control
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowRoute {
    Refuse,
    Original,
    Consume,
}

/// Rule — A quarantined row is refused. A sealed row is read from its original bytes, and only another row may be consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures row_route_rule(quarantined, sealed, route)))]
pub fn row_route(quarantined: bool, sealed: bool) -> RowRoute {
    if quarantined {
        RowRoute::Refuse
    } else if sealed {
        RowRoute::Original
    } else {
        RowRoute::Consume
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewRow {
    Plain,
    Admitted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewRowRefusal {
    NeedsAdmission,
    Fingerprint,
}

/// Rule — A Sandbox with an origin is written only with an admission fingerprint. One that is no SHA-256 in lower case is refused for every Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_row_rule(origin, fingerprint, result)))]
pub fn new_row(origin: Option<&str>, fingerprint: Option<&[u8]>) -> Result<NewRow, NewRowRefusal> {
    match fingerprint {
        Some(digest) => {
            if !lower_hex_64(digest) {
                Err(NewRowRefusal::Fingerprint)
            } else if origin.is_some() {
                Ok(NewRow::Admitted)
            } else {
                Ok(NewRow::Plain)
            }
        }
        None => {
            if origin.is_some() {
                Err(NewRowRefusal::NeedsAdmission)
            } else {
                Ok(NewRow::Plain)
            }
        }
    }
}

/// Rule — A row without its admission and a damaged fingerprint are reported in their own words.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures new_row_refusal_rule(refusal, text)))]
pub fn new_row_refusal_text(refusal: NewRowRefusal) -> &'static str {
    match refusal {
        NewRowRefusal::NeedsAdmission => "origin-bound sandboxes require atomic admission",
        NewRowRefusal::Fingerprint => "sandbox admission fingerprint is invalid",
    }
}

/// Rule — A row is replaced without a retirement archive or with a verified one, and never while its verification is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures replacement_row_rule(archive, allowed)))]
pub fn replacement_row_allowed<E>(archive: Option<Option<&E>>) -> bool {
    match archive {
        None => true,
        Some(verified) => verified.is_some(),
    }
}
