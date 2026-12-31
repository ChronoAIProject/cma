//! Preserve the migration journal order and the original terminal retention rules.

use crate::admission::JournalStatus;
use crate::ledger_import_budget::{Charge, charge_import_metadata};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_retention_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetainedHistory {
    pub count: usize,
    pub has_failure: bool,
}

// Rule — Order retained sources by original modification time, scope and operation text.
#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures retained_journal_order_rule(modified, scope, operation, key),
))]
pub fn retained_journal_order<'a>(
    modified: (i64, i64),
    scope: u64,
    operation: &'a str,
) -> ((i64, i64), u64, &'a str) {
    (modified, scope, operation)
}

// Rule — Hold the first failure or an authority witness even at the terminal cap.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures retained_journal_history_rule(status, has_authority, history, next),
))]
pub fn retain_journal_history(
    status: JournalStatus,
    has_authority: bool,
    history: RetainedHistory,
) -> Option<RetainedHistory> {
    let failed = matches!(status, JournalStatus::Failed);
    if history.count == 256 && !has_authority && (!failed || history.has_failure) {
        return None;
    }
    let count = if history.count < 256 {
        history.count + 1
    } else {
        256
    };
    Some(RetainedHistory {
        count,
        has_failure: history.has_failure || failed,
    })
}

// Rule — Hold the charged index total at an 8 MiB refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(charged =>
    ensures retained_index_charge_rule(metadata, key@, charged),
))]
pub fn charge_retained_index(metadata: usize, key: &[u8]) -> Charge<usize> {
    charge_import_metadata(metadata, key.len(), 8 * 1024 * 1024)
}
