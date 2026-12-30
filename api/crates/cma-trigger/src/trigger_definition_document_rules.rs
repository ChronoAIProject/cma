//! Readback rules for schema-v1 Trigger definitions and immutable revisions.

use crate::launch_store_document_rules::{stored_nullable_text_matches, StoredNullable};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("trigger_definition_document_rules_spec.rs");

// Rule — Legacy definitions may omit the archive projection only when the record has no archive time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures archive_projection_result(observed, expected, r)))]
pub fn archive_projection_matches(observed: StoredNullable<&str>, expected: Option<&str>) -> bool {
    match observed {
        StoredNullable::Missing => expected.is_none(),
        other => stored_nullable_text_matches(other, expected),
    }
}

// Rule — A tombstone requires the deleted-account owner and a positive stored mutation version.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publisher_tombstone_result(deleted, owner, deleted_account, version, r)))]
pub fn publisher_tombstone_valid(
    deleted: bool,
    owner: &str,
    deleted_account: &str,
    version: Option<i64>,
) -> bool {
    !deleted || (owner == deleted_account && matches!(version, Some(value) if value >= 1))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RevisionFenceFlag {
    Missing,
    Disabled,
    Enabled,
    InvalidType,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RevisionFenceTime {
    Missing,
    DateTime,
    InvalidType,
}

// Rule — An enabled fence requires a BSON timestamp. Legacy and disabled fences require none.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures revision_fence_result(flag, time, r)))]
pub fn revision_fence(flag: RevisionFenceFlag, time: RevisionFenceTime) -> Option<bool> {
    match (flag, time) {
        (RevisionFenceFlag::Missing | RevisionFenceFlag::Disabled, RevisionFenceTime::Missing) => {
            Some(false)
        }
        (RevisionFenceFlag::Enabled, RevisionFenceTime::DateTime) => Some(true),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublisherRevisionKey<'a> {
    pub trigger: &'a str,
    pub public: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedPublisherRevision<'a> {
    pub identity: PublisherRevisionKey<'a>,
    pub publisher_deleted: bool,
    pub erasure_fenced: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PublisherRevisionError {
    WrongIdentity,
}

// Rule — An exact retained revision proves erasure only with its tombstone or its validated fence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures publisher_revision_erasure_result(expected, observed, r)))]
pub fn publisher_revision_erasure(
    expected: PublisherRevisionKey<'_>,
    observed: Option<RetainedPublisherRevision<'_>>,
) -> Result<bool, PublisherRevisionError> {
    let Some(row) = observed else {
        return Ok(false);
    };
    if row.identity.trigger != expected.trigger
        || row.identity.public != expected.public
        || row.identity.digest != expected.digest
    {
        return Err(PublisherRevisionError::WrongIdentity);
    }
    Ok(row.publisher_deleted || row.erasure_fenced)
}
