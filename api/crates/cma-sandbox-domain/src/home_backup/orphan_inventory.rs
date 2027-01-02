use super::HomeBackupError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("orphan_inventory_spec.rs");

/// Rule — Restart an expired or invalid inventory listing from the first page.
#[cfg_attr(verus_keep_ghost, verus_spec(restart =>
    ensures restart == orphan_inventory_restart_rule(error),
))]
pub fn orphan_inventory_requires_restart(error: &HomeBackupError) -> bool {
    match error {
        HomeBackupError::Invalid(_) | HomeBackupError::Conflict => true,
        HomeBackupError::Exhausted
        | HomeBackupError::Unavailable
        | HomeBackupError::CommitUnknown => false,
    }
}
