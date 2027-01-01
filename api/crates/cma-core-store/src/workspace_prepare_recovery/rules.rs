//! Decide which never-ready Workspace may be prepared again and what its row must show.

use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::WorkspaceStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One field of a stored row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredField {
    Missing,
    Null,
    Stored,
}

/// What the row and the record of a Workspace hold before it is prepared again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RecoveryCustody<'a> {
    pub status: WorkspaceStatus,
    pub ready_at: Option<&'a str>,
    /// The fence of the work lease in the record.
    pub work_fence: Option<u64>,
    /// The numbered lease of the row.
    pub operation: StoredField,
}

// Rule — A discarded initialization is a numbered Create operation with a fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures discarded_lease_rule(kind, fence, valid)))]
pub fn discarded_lease_is_valid(kind: MajorOpKind, fence: u64) -> bool {
    matches!(kind, MajorOpKind::CreateWorkspace) && fence > 0
}

// Rule — Only a Failed Workspace is prepared again, one that was never ready and that no work lease and no numbered lease holds.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures recovery_custody_rule(custody, open)))]
pub fn recovery_can_start(custody: RecoveryCustody<'_>) -> bool {
    matches!(custody.status, WorkspaceStatus::Failed)
        && custody.ready_at.is_none()
        && custody.work_fence.is_none()
        && !matches!(custody.operation, StoredField::Stored)
}

// Rule — A failure of the discarded class counts only together with the lease that was discarded.
#[cfg_attr(verus_keep_ghost, verus_spec(evidenced => ensures discarded_failure_rule(class, discarded, lease_fence, evidenced)))]
pub fn failure_has_its_lease(
    class: Option<&str>,
    discarded: &str,
    lease_fence: Option<u64>,
) -> bool {
    match class {
        Some(class) => class != discarded || lease_fence.is_some(),
        None => true,
    }
}

// Rule — A Workspace that gave up its slot needs a free one. One that still holds its slot is not counted.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures recovery_slot_rule(reserved, maximum, available)))]
pub fn slot_is_available(reserved: Option<u64>, maximum: u64) -> bool {
    match reserved {
        Some(reserved) => reserved < maximum,
        None => true,
    }
}

// Rule — Every value except null is stored. `null` is absent for a missing field.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures prepare_field_rule(null, field)))]
pub fn stored_field(null: Option<bool>) -> StoredField {
    match null {
        None => StoredField::Missing,
        Some(true) => StoredField::Null,
        Some(false) => StoredField::Stored,
    }
}

// Rule — Only a Workspace with a stored removal gave up its slot, so only then the slots are counted.
#[cfg_attr(verus_keep_ghost, verus_spec(counted => ensures prepare_recovery_count_rule(removed_at, counted)))]
pub fn slots_are_counted(removed_at: StoredField) -> bool {
    matches!(removed_at, StoredField::Stored)
}

/// A failed step of the recovery transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryFailure {
    ParentLock { not_ready: bool },
    Replacement { duplicate_key: bool },
}

// Rule — A parent that is not ready and a duplicate key are recovery conflicts. Every other failure is reported as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(conflicts => ensures recovery_failure_rule(failure, conflicts)))]
pub fn failure_is_conflict(failure: RecoveryFailure) -> bool {
    match failure {
        RecoveryFailure::ParentLock { not_ready } => not_ready,
        RecoveryFailure::Replacement { duplicate_key } => duplicate_key,
    }
}
