#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Absence is durable only with no witness key and two present, empty arrays.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == persisted_journal_rule(has_witness, receipts, cleanup)))]
pub fn persisted_journal_empty(
    has_witness: bool,
    receipts: Option<usize>,
    cleanup: Option<usize>,
) -> bool {
    !has_witness && receipts == Some(0) && cleanup == Some(0)
}

/// Agent journal state and the persisted evidence must independently be empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == effect_journal_rule(no_original, no_recoveries, no_cleanup_time, no_order, persisted_empty)))]
pub fn journal_empty(
    no_original: bool,
    no_recoveries: bool,
    no_cleanup_time: bool,
    no_order: bool,
    persisted_empty: bool,
) -> bool {
    no_original && no_recoveries && no_cleanup_time && no_order && persisted_empty
}

/// A lifecycle reservation and an empty journal are both required.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == undispatched_no_open_rule(no_runtime_effects, journal_is_empty)))]
pub fn no_open(no_runtime_effects: bool, journal_is_empty: bool) -> bool {
    no_runtime_effects && journal_is_empty
}

/// Local control needs the same lifecycle operation on both records and intact placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_eligibility_rule(agent_operation, parent_operation, parent_available, profile_matches, worktree_unmaterialized, no_open_record)))]
pub fn qualifies(
    agent_operation: Option<&str>,
    parent_operation: Option<&str>,
    parent_available: bool,
    profile_matches: bool,
    worktree_unmaterialized: bool,
    no_open_record: bool,
) -> bool {
    let (Some(agent), Some(parent)) = (agent_operation, parent_operation) else {
        return false;
    };
    agent == parent
        && parent_available
        && profile_matches
        && worktree_unmaterialized
        && no_open_record
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceState {
    Available,
    Preparing,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopGate {
    Allowed,
    RequireUndispatched,
    Denied,
}

/// A Preparing Workspace can use only the local claim path with no-Open evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_stop_rule(state, local_claim, result)))]
pub fn stop_gate(state: WorkspaceState, local_claim: bool) -> StopGate {
    match state {
        WorkspaceState::Available => StopGate::Allowed,
        WorkspaceState::Preparing if local_claim => StopGate::RequireUndispatched,
        _ => StopGate::Denied,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlStatus {
    Stopping,
    Deleting,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationPlan {
    Stop,
    OfflineDelete,
    UndispatchedDelete,
    Delegate,
}

/// Paused delete with no runtime uses the offline proof before undispatched delete.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_publication_rule(status, paused, no_runtime, undispatched, result)))]
pub fn publication_plan(
    status: ControlStatus,
    paused: bool,
    no_runtime: bool,
    undispatched: bool,
) -> PublicationPlan {
    match status {
        ControlStatus::Stopping if undispatched => PublicationPlan::Stop,
        ControlStatus::Deleting if paused && no_runtime => PublicationPlan::OfflineDelete,
        ControlStatus::Deleting if undispatched => PublicationPlan::UndispatchedDelete,
        _ => PublicationPlan::Delegate,
    }
}

// Rule — A paused Sandbox's retained fence must be present and positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_fence_rule(observed, result)))]
pub fn positive_offline_fence(observed: Option<i64>) -> Option<u64> {
    let observed = observed?;
    if observed <= 0 {
        return None;
    }
    Some(observed as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OfflineTarget<'a> {
    pub agent: &'a str,
    pub path: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReadyWitness<'a> {
    pub agent: &'a str,
    pub path: &'a str,
    pub key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PinnedOpenWitness<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub key: &'a str,
}

// Rule — The matching ready receipt takes precedence over the matching pinned Open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_materialization_rule(target, ready, pinned, result)))]
pub fn materialization_key<'a>(
    target: OfflineTarget<'_>,
    ready: Option<ReadyWitness<'a>>,
    pinned: Option<PinnedOpenWitness<'a>>,
) -> Option<&'a str> {
    if let Some(ready) = ready {
        if ready.agent == target.agent && ready.path == target.path {
            return Some(ready.key);
        }
    }
    if let Some(pinned) = pinned {
        if pinned.agent == target.agent
            && pinned.workspace == target.workspace
            && pinned.worktree == target.worktree
        {
            return Some(pinned.key);
        }
    }
    None
}

// Rule — Without materialized runtime evidence, only durable absence permits offline deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == offline_delete_rule(key, no_open, workspace_control, unclaimed_manual)))]
pub fn permits_offline_delete(
    key: Option<&str>,
    no_open: bool,
    workspace_control: bool,
    unclaimed_manual: bool,
) -> bool {
    key.is_some() || no_open || (workspace_control && unclaimed_manual)
}

// Rule — A staged local stop must retain its eligibility and the originally claimed executing lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == local_stop_guard_rule(eligible, stopping, observed_revision, claimed_revision, same_lease, stop_lease, executing)))]
pub fn stage_stop_matches(
    eligible: bool,
    stopping: bool,
    observed_revision: u64,
    claimed_revision: u64,
    same_lease: bool,
    stop_lease: bool,
    executing: bool,
) -> bool {
    eligible
        && stopping
        && observed_revision == claimed_revision
        && same_lease
        && stop_lease
        && executing
}
