//! Classify the retained child fence and the exact mirrored retirement update.

use crate::sandbox_storage::retirement_child_fence::rules::retirement_participant_matches;
use crate::work_schema::envelope::rules::stored_fence_is_valid;
use crate::workspace_orphan_deferral::rules::orphan_next_revision;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_child_rules_spec.rs");

/// A missing or null lease is known unleased. An unreadable fence needs a fresh read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_known_fence_result(observed, result)))]
pub fn child_known_fence(observed: Option<Option<i64>>) -> Option<Option<u64>> {
    match observed {
        Some(None) => Some(None),
        Some(Some(fence)) if stored_fence_is_valid(Some(fence)) => Some(Some(fence as u64)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChildStatusObservation<'a, E> {
    pub outer_owner: Result<&'a str, E>,
    pub record_owner: Result<&'a str, E>,
    pub record_sandbox: Result<&'a str, E>,
    pub same_id: bool,
    pub same_status: bool,
    pub same_revision: bool,
    pub revision: Result<i64, E>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ChildStatusRefusal<E> {
    Decode(E),
    Lineage,
    RevisionOverflow,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ChildStatusFields<'a> {
    pub status: (&'static str, &'a str),
    pub record_status: (&'static str, &'a str),
    pub revision: (&'static str, i64),
    pub record_revision: (&'static str, i64),
}

/// Require the actual child lineage before returning the exact next mirrored fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures child_status_fields_result(&observed, owner, sandbox, status, &result)
))]
pub fn retirement_child_status_fields<'a, E>(
    observed: Result<ChildStatusObservation<'_, E>, E>,
    owner: &str,
    sandbox: &str,
    status: &'a str,
) -> Result<ChildStatusFields<'a>, ChildStatusRefusal<E>> {
    let row = match observed {
        Ok(row) => row,
        Err(error) => return Err(ChildStatusRefusal::Decode(error)),
    };
    let (Ok(outer_owner), Ok(record_owner), Ok(record_sandbox)) =
        (row.outer_owner, row.record_owner, row.record_sandbox)
    else {
        return Err(ChildStatusRefusal::Lineage);
    };
    if outer_owner != owner
        || !retirement_participant_matches(sandbox, owner, record_sandbox, record_owner)
        || !row.same_id
        || !row.same_status
        || !row.same_revision
    {
        return Err(ChildStatusRefusal::Lineage);
    }
    let revision = match row.revision {
        Ok(revision) => revision,
        Err(error) => return Err(ChildStatusRefusal::Decode(error)),
    };
    let Some(revision) = orphan_next_revision(revision) else {
        return Err(ChildStatusRefusal::RevisionOverflow);
    };
    Ok(ChildStatusFields {
        status: ("status", status),
        record_status: ("record.status", status),
        revision: ("revision", revision),
        record_revision: ("record.revision", revision),
    })
}
