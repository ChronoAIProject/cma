//! Private evidence and replay authority before exchanging a Skill.
use crate::skill_destination::FileFault;
use crate::filesystem_rules::PathPart;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_exchange_spec.rs");

/// Reclassify an outcome as a recovery conflict only if a terminal result still has a readable stat.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_conflict_rule(retryable, evidence, result)))]
pub fn journal_conflict(retryable: Option<bool>, evidence: Option<Result<(), ()>>) -> bool {
    matches!(retryable, Some(false)) && matches!(evidence, Some(Ok(())))
}

/// A preparation failure allows best-effort cleanup only when the proof is known absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failed_stage_cleanup_rule(failed, evidence, result)))]
pub fn failed_stage_cleanup(failed: Option<bool>, evidence: Option<FileFault>) -> bool {
    failed.is_some() && matches!(evidence, Some(FileFault::Absent))
}

/// Only a transient failure before durable proof publication can consume the last attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_exhausted_rule(before, retry, journal, result)))]
pub fn retry_exhausted(before: bool, retry: Option<bool>, journal: Option<(u32, u32)>) -> bool {
    match journal { Some((count, limit)) => before && matches!(retry, Some(true)) && count >= limit, None => false }
}

/// Older evidence can omit an inode; a recorded inode must be observed and equal on the checked home volume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exchange_identity_rule(saved, current, result)))]
pub fn exchange_identity(saved: Option<(u64,u64)>, current: Option<(u64,u64)>) -> bool {
    match (saved,current) { (None, _) => true, (Some(expected), Some(actual)) => crate::skill_custody::recorded_inode(expected.1, actual.1), _ => false }
}

/// Only paired comparison custody and tree evidence permit moving the comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allow_comparison_cleanup_rule(directory, tree, result)))]
pub fn allow_comparison_cleanup(directory: Option<(u64,u64)>, tree: Option<&str>) -> bool {
    directory.is_some() && tree.is_some()
}

/// Sync the directory parent only on successful creation; tolerate a preexisting entry without an extra sync.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sync_evidence_parent_rule(created, result)))]
pub fn sync_evidence_parent(created: Option<FileFault>) -> bool {
    created.is_none()
}

/// Undocumented recovery requires an isolation journal or an attempted live stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_unrecorded_rule(proof, isolation, attempts, source, result)))]
pub fn resume_unrecorded(proof: Option<()>, isolation: Option<bool>, attempts: u32, source: Option<bool>) -> bool {
    proof.is_some() || matches!(isolation, Some(true)) || (attempts > 0 && matches!(source, Some(true)))
}

/// An unrecorded predecessor needs a live or already isolated target and an uninterrupted positive journal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sealed_attempt_rule(record, isolation, attempts, source, partial, result)))]
pub fn sealed_attempt(record: Option<()>, isolation: Option<bool>, attempts: u32, source: Option<bool>, partial: Option<()>) -> bool {
    resume_unrecorded(record, isolation, attempts, source) && attempts != 0 && partial.is_none()
}

/// A comparison record with retained owner additions cannot authorize reclaiming the isolated stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaim_recorded_rule(policy, result)))]
pub fn reclaim_recorded(policy: Option<bool>) -> bool {
    matches!(policy, Some(false))
}

/// A fresh isolation name must be absent in the retained parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_candidate_rule(code, result)))]
pub fn isolation_candidate(code: Option<&str>) -> bool {
    match code { Some(value) => crate::skill_custody::missing_entry(value), None => false }
}

/// Exclude only the same normalized stage path from sibling charging.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skip_current_rule(entry, current, result)))]
pub fn skip_current(entry: &[PathPart<'_>], current: &[PathPart<'_>]) -> bool {
    entry.len() == current.len() && crate::filesystem_rules::path_components_equal(entry, 0, current, 0, entry.len())
}

/// A held allocation is ready for search only on the destination volume and with no directory entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures private_allocation_rule(source, destination, entries, result)))]
pub fn private_allocation(source: u64, destination: u64, entries: usize) -> bool {
    crate::skill_custody::same_device(source, destination) && crate::skill_custody::vacant_directory(entries)
}

/// A missing or partial attempt closes the retry history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attempt_gap_rule(missing, interrupted, result)))]
pub fn attempt_gap(missing: bool, interrupted: Option<()>) -> bool {
    missing || interrupted.is_some()
}

/// An interrupted attempt may follow only the complete contiguous prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_free_attempt_rule(count, index, result)))]
pub fn first_free_attempt(count: u32, index: u32) -> bool {
    count < u32::MAX && count + 1 == index
}
