//! The retained-copy expiry boundary in canonical Unix seconds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("backup_retention_spec.rs");

/// New expiry admission begins at the retention deadline, including equality.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures retention_due_rule(expires_at, now, due)))]
pub fn retention_is_due(expires_at: u64, now: u64) -> bool {
    expires_at <= now
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures backup_counter_successor_rule(value, next)))]
pub(crate) fn backup_counter_successor(value: u64) -> Option<u64> {
    if value < i64::MAX as u64 {
        Some(value + 1)
    } else {
        None
    }
}

/// Check a deletion claim before parsing the new lease's deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures backup_claim_authority_rule(
    eligible, restore_pins, previous_live, next_fence, lease_fence, allowed
)))]
pub(crate) fn backup_claim_authority(
    eligible: bool,
    restore_pins: u32,
    previous_live: bool,
    next_fence: u64,
    lease_fence: u64,
) -> bool {
    eligible && restore_pins == 0 && !previous_live && next_fence == lease_fence
}

/// Validated catalog status for an observed copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OrphanCatalogStatus {
    Missing,
    Recorded,
    Deleting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeBackupOrphanDecision {
    Catalogued,
    AwaitEvidence,
    /// Recover the original metadata and apply the fixed retention policy.
    ImportByCreationTime,
    /// Persist deletion admission before effects; this is not a deletion receipt.
    AdmitDeletion,
}

/// Select the action after checking observation shape and catalog identity.
#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures orphan_disposition_rule(catalog, tombstoned, complete_evidence, decision)
))]
pub fn orphan_disposition(
    catalog: OrphanCatalogStatus,
    tombstoned: bool,
    complete_evidence: bool,
) -> HomeBackupOrphanDecision {
    use HomeBackupOrphanDecision::*;
    if tombstoned || matches!(catalog, OrphanCatalogStatus::Deleting) {
        AdmitDeletion
    } else if matches!(catalog, OrphanCatalogStatus::Recorded) {
        Catalogued
    } else if complete_evidence {
        ImportByCreationTime
    } else {
        AwaitEvidence
    }
}
