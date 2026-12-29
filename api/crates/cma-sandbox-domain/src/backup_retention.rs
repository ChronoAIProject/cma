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
