//! History window used during Home Backup retention publication.

use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupError, HomeBackupRetention, HomeBackupState,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retention_rules_spec.rs");

// The thirtieth preceding local day is included in full. UTC+08:00 is fixed.
#[cfg_attr(verus_keep_ghost, verus_spec(cutoff =>
    ensures home_backup_history_cutoff_rule(seconds, cutoff)
))]
pub fn home_backup_history_cutoff(seconds: u64) -> u64 {
    let earliest = if seconds >= 2_592_000 {
        seconds - 2_592_000
    } else {
        0
    };
    // Even at u64::MAX, the window subtraction leaves room for the offset.
    let shifted = earliest + 28_800;
    let midnight = shifted - shifted % 86_400;
    if midnight >= 28_800 {
        midnight - 28_800
    } else {
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_history_row_rule(previous_rows, allowed)
))]
pub fn home_backup_history_row_allowed(previous_rows: usize) -> bool {
    previous_rows < 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures home_backup_history_query_limit_rule(limit)
))]
pub fn home_backup_history_query_limit() -> i64 {
    4097
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeBackupRetentionTarget<'a> {
    Incoming,
    Skip,
    Replace(&'a HomeBackup),
}

/// Select the incoming row or the first historical row with this exact backup ID.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures home_backup_retention_target_rule(id, incoming_id, history@, selected, target)
))]
pub fn home_backup_retention_target<'a>(
    id: &str,
    incoming_id: &str,
    history: &'a [HomeBackup],
    selected: &HomeBackupRetention,
) -> Result<HomeBackupRetentionTarget<'a>, HomeBackupError> {
    if id == incoming_id {
        return Ok(HomeBackupRetentionTarget::Incoming);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= history.len(),
            id@ != incoming_id@,
            forall |i: int| 0 <= i < index ==> #[trigger] history@[i].id@ != id@,
        decreases history.len() - index,
    ))]
    while index < history.len() {
        let row = &history[index];
        if row.id.as_str() == id {
            if matches!(row.state, HomeBackupState::Ready)
                && (row.retention.class as u8 != selected.class as u8
                    || row.retention.expires_at.as_str() != selected.expires_at.as_str())
            {
                return Ok(HomeBackupRetentionTarget::Replace(row));
            }
            return Ok(HomeBackupRetentionTarget::Skip);
        }
        index += 1;
    }
    Err(HomeBackupError::Conflict)
}
