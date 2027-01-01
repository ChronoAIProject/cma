//! Legacy Sandbox convergence decisions independent of stored BSON and writes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("convergence_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvergenceAction {
    KeepActive,
    ReturnPaused,
    FailProvisioning,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_action_rule(status, result)))]
pub fn convergence_action(status: &str) -> ConvergenceAction {
    if status == "credential_rotating" {
        ConvergenceAction::KeepActive
    } else if status == "reviving" {
        ConvergenceAction::ReturnPaused
    } else {
        ConvergenceAction::FailProvisioning
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ConvergenceWork<'a> {
    pub status: &'a str,
    pub clear_operation: bool,
    pub release_owner_slot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_work_rule(action, &result)))]
pub fn convergence_work(action: ConvergenceAction) -> ConvergenceWork<'static> {
    match action {
        ConvergenceAction::KeepActive => ConvergenceWork {
            status: "active",
            clear_operation: false,
            release_owner_slot: false,
        },
        ConvergenceAction::ReturnPaused => ConvergenceWork {
            status: "paused",
            clear_operation: true,
            release_owner_slot: false,
        },
        ConvergenceAction::FailProvisioning => ConvergenceWork {
            status: "failed",
            clear_operation: true,
            release_owner_slot: true,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_identity_rule(requested, original_owner, recorded, recorded_owner, result)))]
pub fn convergence_identity(
    requested: &str,
    original_owner: &str,
    recorded: &str,
    recorded_owner: &str,
) -> bool {
    requested == recorded && original_owner == recorded_owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_counters_rule(revision, embedded, fence, result)))]
pub fn convergence_counters(revision: i64, embedded: i64, fence: i64) -> Option<(i64, i64)> {
    if revision <= 0
        || revision != embedded
        || fence <= 0
        || revision == i64::MAX
        || fence == i64::MAX
    {
        return None;
    }
    Some((revision + 1, fence + 1))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_write_rule(modified, result)))]
pub fn convergence_write_confirmed(modified: u64) -> bool {
    modified == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_nonempty_rule(value, result)))]
pub fn convergence_nonempty(value: Option<&str>) -> Option<&str> {
    match value {
        Some(text) if !text.is_empty() => Some(text),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_inventory_rule(completed, result)))]
pub fn requires_predecessor_inventory(completed: bool) -> bool {
    !completed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspended_runtime_rule(runtime, receipt, result)))]
pub fn suspended_runtime<T>(runtime: Option<&T>, receipt: bool) -> Option<&T> {
    if receipt {
        runtime
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_bootstrap_rule(active, migration, index_ready, result)))]
pub fn needs_revive_bootstrap(active: Option<&str>, migration: &str, index_ready: bool) -> bool {
    !index_ready || matches!(active, Some(id) if id == migration)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_drain_rule(rows, result)))]
pub fn revive_drained(rows: usize) -> bool {
    rows == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StoredConvergenceInteger {
    Narrow(i32),
    Wide(i64),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_integer_rule(input, result)))]
pub fn convergence_integer(input: StoredConvergenceInteger) -> Option<i64> {
    match input {
        StoredConvergenceInteger::Narrow(value) => Some(value as i64),
        StoredConvergenceInteger::Wide(value) => Some(value),
        StoredConvergenceInteger::Invalid => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConvergenceDocument<T> {
    Absent,
    Present(T),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_document_rule(&input, &result)))]
pub fn convergence_document<T>(input: ConvergenceDocument<T>) -> Result<Option<T>, &'static str> {
    match input {
        ConvergenceDocument::Absent => Ok(None),
        ConvergenceDocument::Present(value) => Ok(Some(value)),
        ConvergenceDocument::Invalid => Err("invalid legacy sandbox record"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures paused_recovery_rule(recovery, result)))]
pub fn paused_recovery_unset<T>(recovery: Option<&T>) -> Option<&'static str> {
    if recovery.is_some() {
        Some("record.lifecycle.home_recovery.resume_pause")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_row_identity_rule(&id, &result)))]
pub fn revive_row_identifier<T>(id: Option<T>) -> Result<T, ()> {
    match id {
        Some(value) => Ok(value),
        None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConvergenceShard<T> {
    Preserve(T),
    DeriveFromId,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures convergence_shard_rule(&stored, &result)))]
pub fn convergence_shard<T>(stored: Option<T>) -> ConvergenceShard<T> {
    match stored {
        Some(value) => ConvergenceShard::Preserve(value),
        None => ConvergenceShard::DeriveFromId,
    }
}

#[cfg(test)]
#[path = "convergence_rules_tests.rs"]
mod tests;
