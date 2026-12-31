//! Ownership of interrupted Skill stages and their isolated cleanup entries.
use crate::skill_preparation::{isolation_retired, legacy_evidence};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_recovery_spec.rs");

/// Select how to use the predecessor journal before reading attempt records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    Unrecorded,
    Recorded,
    Current,
    Conflict,
}

/// Only a request with neither modern preparation nor publication evidence enters predecessor recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_search_rule(prepared, publication, result)))]
pub fn legacy_search(prepared: bool, publication: Option<bool>) -> bool {
    !prepared && matches!(publication, Some(false))
}

/// Reject damaged evidence or an orphan receipt, skip modern proofs and admit only legacy records or unreceipted absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures predecessor_origin_rule(record, receipt, result)))]
pub fn predecessor_origin(record: Result<Option<(bool, bool, bool, bool)>, ()>, receipt: Option<()>) -> Recovery {
    match record {
        Ok(Some((candidate, previous, comparison, tree)))
            if legacy_evidence(candidate, previous, comparison, tree) => Recovery::Recorded,
        Ok(Some(_)) => Recovery::Current,
        Ok(None) if receipt.is_none() => Recovery::Unrecorded,
        _ => Recovery::Conflict,
    }
}

/// Probe an unrecorded stage only after at least one attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures probe_unrecorded_rule(attempts, result)))]
pub fn probe_unrecorded(attempts: u32) -> bool {
    attempts != 0
}

/// Owner additions or an unreadable listing prevent stage reclamation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaim_permitted_rule(retain_previous, entries, result)))]
pub fn reclaim_permitted(retain_previous: bool, entries: Option<usize>) -> bool {
    !retain_previous && entries.is_some()
}

/// The predecessor format requires exactly two directory entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_width_rule(entries, result)))]
pub fn stage_width(entries: usize) -> bool {
    entries == 2
}

/// Only the new tree and the previous tree belong to an interrupted preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_member_rule(name, result)))]
pub fn stage_member(name: &str) -> bool {
    name == "new" || name == "previous"
}

/// A saved record permits a live source only before durable isolation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_isolation_rule(isolated, staged, result)))]
pub fn resume_isolation(isolated: bool, staged: Option<()>) -> bool {
    !isolated || staged.is_none()
}

/// An isolation record is created only for a held stage with no record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_isolation_rule(record, staged, result)))]
pub fn new_isolation(record: Option<()>, staged: Option<()>) -> bool {
    record.is_none() && staged.is_some()
}

/// The first held isolated inode must be synced before marking it durable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_commit_rule(isolated, held, result)))]
pub fn isolation_commit(isolated: bool, held: Option<()>) -> bool {
    !isolated && held.is_some()
}

/// An occupied active name or an absent isolation without both durable flags prevents completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_source_rule(active, held, isolated, reclaim, result)))]
pub fn retired_source(active: bool, held: Option<()>, isolated: bool, reclaim: bool) -> bool {
    !active && (held.is_some() || isolation_retired(isolated, reclaim))
}

/// A failed open or listing cannot establish an empty stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_empty_rule(entries, result)))]
pub fn settled_empty(entries: Option<usize>) -> bool {
    match entries { Some(count) => count == 0, None => false }
}

/// Every successful extraction isolation must reach the trash queue.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures extraction_queued_rule(moved, queued, result)))]
pub fn extraction_queued(moved: bool, queued: Option<bool>) -> bool {
    !moved || matches!(queued, Some(true))
}

/// Only zero means the descriptor-relative unlink completed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unlinked_rule(status, result)))]
pub fn unlinked(status: i32) -> bool {
    status == 0
}

/// Only an already existing private allocation allows a failed mkdirat to resume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_retry_rule(code, exists, result)))]
pub fn allocation_retry(code: Option<i32>, exists: i32) -> bool {
    match code { Some(value) => value == exists, None => false }
}
