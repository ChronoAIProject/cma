//! Classify the retained child fence and the exact mirrored retirement update.

use crate::sandbox_storage::retirement_child_fence::rules::retirement_participant_matches;
use crate::work_schema::envelope::rules::stored_fence_is_valid;
use crate::workspace_orphan_deferral::rules::orphan_next_revision;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_child_rules_spec.rs");

/// The exact retained lease or nested fence BSON shape.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ChildFenceObservation {
    LeaseMissing,
    LeaseNull,
    LeaseWrongType,
    FenceMissing,
    FenceNull,
    FenceWrongType,
    FenceInt32(i32),
    FenceInt64(i64),
}

/// A missing or null lease is known unleased. An unreadable fence needs a fresh read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_known_fence_result(observed, result)))]
pub fn child_known_fence(observed: ChildFenceObservation) -> Option<Option<u64>> {
    let fence = match observed {
        ChildFenceObservation::LeaseMissing | ChildFenceObservation::LeaseNull => {
            return Some(None)
        }
        ChildFenceObservation::FenceInt32(value) => i64::from(value),
        ChildFenceObservation::FenceInt64(value) => value,
        _ => return None,
    };
    if stored_fence_is_valid(Some(fence)) {
        Some(Some(fence as u64))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChildStatusObservation<'a, Value, E> {
    pub outer_owner: Result<&'a str, E>,
    pub record_owner: Result<&'a str, E>,
    pub record_sandbox: Result<&'a str, E>,
    pub id: (Option<&'a Value>, Option<&'a Value>),
    pub status: (Option<&'a Value>, Option<&'a Value>),
    pub mirror_revision: (Option<&'a Value>, Option<&'a Value>),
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
    requires child_lineage_answers(&observed, owner, sandbox, equal),
    ensures child_status_fields_result(&observed, owner, sandbox, status, equal, &result),
))]
pub fn retirement_child_status_fields<'a, 'v, Value, E>(
    observed: Result<ChildStatusObservation<'v, Value, E>, E>,
    owner: &str,
    sandbox: &str,
    status: &'a str,
    equal: impl Fn(Option<&'v Value>, Option<&'v Value>) -> bool,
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
        || !equal(row.id.0, row.id.1)
        || !equal(row.status.0, row.status.1)
        || !equal(row.mirror_revision.0, row.mirror_revision.1)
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
