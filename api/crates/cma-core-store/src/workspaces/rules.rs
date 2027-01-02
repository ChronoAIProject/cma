//! Decide the query columns, the save admission and the write route of Workspace rows.

use cma_sandbox_domain::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OriginKind {
    Manual,
    Profile,
    Trigger,
    Lifecycle,
}

/// The seven text columns that repeat fields of the record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceTexts<T> {
    pub id: T,
    pub sandbox: T,
    pub owner: T,
    pub name: T,
    pub origin: T,
    pub status: T,
    pub ready_at: T,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredColumn<T> {
    Absent,
    Null,
    Value(T),
    Other,
}

/// The number and flag columns, each only in the exact type that the writer uses.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceCounters<N, F> {
    pub next_worktree: N,
    pub revision: N,
    pub pending: F,
}

/// What the save compares between the stored and the submitted Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceSave<'a> {
    pub expected: u64,
    pub stored_revision: u64,
    pub revision: u64,
    pub execution_kept: bool,
    pub stored_status: WorkspaceStatus,
    pub status: WorkspaceStatus,
    pub stored_owner: &'a str,
    pub owner: &'a str,
    pub stored_sandbox: &'a str,
    pub sandbox: &'a str,
    pub ready_at: Option<&'a str>,
    pub resolved_commit: Option<&'a str>,
    pub authority: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveRoute<'a> {
    Conflict,
    ReadyTimeMissing,
    CommitMissing,
    AppendReady {
        event_at: &'a str,
        resolved_commit: &'a str,
    },
    Publish,
    Replace,
}

// Rule — Removal releases the name at its own time. A Failed Workspace releases it at its last work time, and only when its initialization was discarded.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures name_release_rule(removed_at, status, failure, discarded, work_ready_at, release)))]
pub fn name_release<'a>(
    removed_at: Option<&'a str>,
    status: WorkspaceStatus,
    failure: Option<&str>,
    discarded: &str,
    work_ready_at: &'a str,
) -> Option<&'a str> {
    if removed_at.is_some() {
        return removed_at;
    }
    match (status, failure) {
        (WorkspaceStatus::Failed, Some(class)) => {
            if class == discarded {
                Some(work_ready_at)
            } else {
                None
            }
        }
        _ => None,
    }
}

// Rule — Every origin has its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures origin_name_rule(origin, name)))]
pub fn origin_name(origin: OriginKind) -> &'static str {
    match origin {
        OriginKind::Manual => "manual",
        OriginKind::Profile => "sandbox_profile",
        OriginKind::Trigger => "trigger",
        OriginKind::Lifecycle => "lifecycle",
    }
}

// Rule — All seven text columns must be present and equal the record.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures workspace_texts_rule(stored, value, agrees)))]
pub fn workspace_texts_agree(
    stored: WorkspaceTexts<Option<&str>>,
    value: WorkspaceTexts<&str>,
) -> bool {
    matches!(stored.id, Some(text) if text == value.id)
        && matches!(stored.sandbox, Some(text) if text == value.sandbox)
        && matches!(stored.owner, Some(text) if text == value.owner)
        && matches!(stored.name, Some(text) if text == value.name)
        && matches!(stored.origin, Some(text) if text == value.origin)
        && matches!(stored.status, Some(text) if text == value.status)
        && matches!(stored.ready_at, Some(text) if text == value.ready_at)
}

// Rule — An optional text column holds the text or null. Only a column that older rows lack may be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures optional_text_rule(stored, value, may_be_absent, agrees)))]
pub fn optional_text_agrees(
    stored: StoredColumn<&str>,
    value: Option<&str>,
    may_be_absent: bool,
) -> bool {
    match (stored, value) {
        (StoredColumn::Value(stored), Some(value)) => stored == value,
        (StoredColumn::Null, None) => true,
        (StoredColumn::Absent, None) => may_be_absent,
        _ => false,
    }
}

// Rule — The profile index holds the exact number, or null for every other origin.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures origin_index_rule(stored, value, agrees)))]
pub fn origin_index_agrees(stored: StoredColumn<i64>, value: Option<u16>) -> bool {
    match (stored, value) {
        (StoredColumn::Value(stored), Some(value)) => stored == value as i64,
        (StoredColumn::Null, None) => true,
        _ => false,
    }
}

// Rule — A row without a shard stays readable. A present shard must be the one of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures workspace_shard_rule(stored, shard, agrees)))]
pub fn workspace_shard_agrees(stored: StoredColumn<i64>, shard: u16) -> bool {
    match stored {
        StoredColumn::Absent => true,
        StoredColumn::Value(stored) => stored == shard as i64,
        _ => false,
    }
}

// Rule — Both counters and the pending flag must equal the record.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures workspace_counters_rule(stored, value, agrees)))]
pub fn workspace_counters_agree(
    stored: WorkspaceCounters<Option<i64>, Option<bool>>,
    value: WorkspaceCounters<i64, bool>,
) -> bool {
    matches!(stored.next_worktree, Some(number) if number == value.next_worktree)
        && matches!(stored.revision, Some(number) if number == value.revision)
        && matches!(stored.pending, Some(pending) if pending == value.pending)
}

/// Which columns of a Workspace row say the same as its record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceRowColumns {
    pub texts: bool,
    pub shard: bool,
    pub origin_index: bool,
    pub origin_launch: bool,
    pub origin_operation: bool,
    pub removed_at: bool,
    pub lease_expiry: bool,
    pub counters: bool,
}

// Rule — A Workspace row is read only when every one of its columns agrees with the record.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures workspace_row_rule(columns, agrees)))]
pub fn workspace_row_agrees(columns: WorkspaceRowColumns) -> bool {
    columns.texts
        && columns.shard
        && columns.origin_index
        && columns.origin_launch
        && columns.origin_operation
        && columns.removed_at
        && columns.lease_expiry
        && columns.counters
}

// Rule — A save follows its expected revision. A Ready Workspace keeps its parent, and the first Ready is written with its event.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures save_route_rule(save, route)))]
pub fn save_route<'a>(save: WorkspaceSave<'a>) -> SaveRoute<'a> {
    let follows = match save.expected.checked_add(1) {
        Some(next) => save.revision == next,
        None => false,
    };
    if save.stored_revision != save.expected || !save.execution_kept || !follows {
        return SaveRoute::Conflict;
    }
    if matches!(save.status, WorkspaceStatus::Ready) {
        if save.owner != save.stored_owner || save.sandbox != save.stored_sandbox {
            return SaveRoute::Conflict;
        }
        if !matches!(save.stored_status, WorkspaceStatus::Ready) {
            return match (save.ready_at, save.resolved_commit) {
                (None, _) => SaveRoute::ReadyTimeMissing,
                (Some(_), None) => SaveRoute::CommitMissing,
                (Some(event_at), Some(resolved_commit)) => SaveRoute::AppendReady {
                    event_at,
                    resolved_commit,
                },
            };
        }
    }
    if save.authority {
        SaveRoute::Publish
    } else {
        SaveRoute::Replace
    }
}

/// A stored column or its copy in the record that identifies one observed Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CandidateField {
    Id,
    Version,
    Shard,
    Sandbox,
    RecordSandbox,
    Owner,
    RecordOwner,
    Revision,
    RecordRevision,
    Status,
    RecordWork,
}

/// How a claim selects the row that it observed. A match query also accepts an array that holds
/// the value. The exact comparisons accept only the value itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CandidatePlan {
    pub matched: [CandidateField; 7],
    pub in_scope: CandidateField,
    pub absent: [&'static str; 2],
    pub exact: [CandidateField; 6],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures candidate_rule(plan)))]
pub fn candidate_plan() -> CandidatePlan {
    CandidatePlan {
        matched: [
            CandidateField::Id,
            CandidateField::Version,
            CandidateField::Shard,
            CandidateField::Sandbox,
            CandidateField::Owner,
            CandidateField::Revision,
            CandidateField::Status,
        ],
        in_scope: CandidateField::Shard,
        absent: [
            "channel_reuse_cleanup_execution",
            "owned_workspace_cleanup_admission_v1",
        ],
        exact: [
            CandidateField::Shard,
            CandidateField::Sandbox,
            CandidateField::RecordSandbox,
            CandidateField::RecordOwner,
            CandidateField::RecordRevision,
            CandidateField::RecordWork,
        ],
    }
}
