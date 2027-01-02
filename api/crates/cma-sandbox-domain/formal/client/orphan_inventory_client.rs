use cma_sandbox_domain::home_backup::{orphan_inventory_requires_restart, HomeBackupError};
use vstd::prelude::*;

verus! {

pub fn check_orphan_inventory_restart() {
    let conflict = orphan_inventory_requires_restart(&HomeBackupError::Conflict);
    let invalid = orphan_inventory_requires_restart(&HomeBackupError::Invalid("malformed listing"));
    let exhausted = orphan_inventory_requires_restart(&HomeBackupError::Exhausted);
    let unavailable = orphan_inventory_requires_restart(&HomeBackupError::Unavailable);
    let unknown = orphan_inventory_requires_restart(&HomeBackupError::CommitUnknown);
    assert(conflict && invalid && !exhausted && !unavailable && !unknown); // checks orphan_inventory_restart_rule with orphan_inventory_client::check_orphan_inventory_restart in home_backup_cases::orphan_inventory_restart_uses_original_errors
}

}
