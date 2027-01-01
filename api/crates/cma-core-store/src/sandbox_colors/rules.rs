//! Revision and identity rules for the owned Sandbox colour palette.

use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PaletteWrite {
    Create { next: i64 },
    Advance { expected: i64, next: i64 },
    InvalidRevision,
}

/// Rule — Create an uninitialized palette, advance a positive signed revision by one, or refuse overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures palette_write_rule(revision, plan)))]
pub fn palette_write(revision: u64) -> PaletteWrite {
    if revision == 0 {
        PaletteWrite::Create { next: 1 }
    } else if revision < i64::MAX as u64 {
        let expected = revision as i64;
        PaletteWrite::Advance {
            expected,
            next: expected + 1,
        }
    } else {
        PaletteWrite::InvalidRevision
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PaletteStoreWrite<'a> {
    Create {
        owner: &'a str,
        schema: i64,
        revision: i64,
    },
    Advance(PaletteUpdate<'a>),
    InvalidRevision,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PaletteUpdate<'a> {
    pub owner: (&'static str, &'a str),
    pub previous: (&'static str, i64),
    pub exclude: (&'static str, &'static str),
    pub set: (&'static str, &'static str, i64),
    pub append: (&'static str, &'static str, &'static str),
}

/// Initialize the owner's palette or append only to its exact revision without replacing an assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures palette_store_write_rule(owner, revision, plan)))]
pub fn palette_store_write(owner: &str, revision: u64) -> PaletteStoreWrite<'_> {
    match palette_write(revision) {
        PaletteWrite::Create { next } => PaletteStoreWrite::Create {
            owner,
            schema: DOCUMENT_SCHEMA_VERSION,
            revision: next,
        },
        PaletteWrite::Advance { expected, next } => PaletteStoreWrite::Advance(PaletteUpdate {
            owner: ("_id", owner),
            previous: ("revision", expected),
            exclude: ("colors.sandbox_id", "$nin"),
            set: ("$set", "revision", next),
            append: ("$push", "colors", "$each"),
        }),
        PaletteWrite::InvalidRevision => PaletteStoreWrite::InvalidRevision,
    }
}

/// Rule — Confirm a palette update exactly when the driver reports a row match.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures palette_update_rule(matched, confirmed)))]
pub fn palette_update_confirmed(matched: u64) -> bool {
    matched != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PaletteHeaderError {
    Schema,
    Revision,
    Owner,
}

/// Rule — Check schema, positive revision and exact owner in that order, then return the stored revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures palette_header_rule(schema, revision, stored_owner, owner, result)))]
pub fn validate_palette_header(
    schema: i64,
    revision: i64,
    stored_owner: &str,
    owner: &str,
) -> Result<u64, PaletteHeaderError> {
    if schema != DOCUMENT_SCHEMA_VERSION {
        return Err(PaletteHeaderError::Schema);
    }
    if revision <= 0 {
        return Err(PaletteHeaderError::Revision);
    }
    if stored_owner != owner {
        return Err(PaletteHeaderError::Owner);
    }
    Ok(revision as u64)
}

/// Rule — Accept a Sandbox colour assignment only when inserting its key does not replace a previous value.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh => ensures fresh_palette_assignment_rule(previous, fresh)))]
pub fn fresh_palette_assignment<T>(previous: Option<&T>) -> bool {
    previous.is_none()
}
