//! Exact Workspace removal evidence shape and conservative origin detection.

use cma_operation_runner::claim::{ProbeCustody, WorkspaceProbe};
use cma_sandbox_domain::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct VictimFields {
    pub agents: &'static str,
    pub worktrees: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures workspace_victim_fields(key_count, fields)))]
pub fn victim_fields(key_count: Option<usize>) -> Option<VictimFields> {
    if key_count == Some(2) {
        Some(VictimFields {
            agents: "agents",
            worktrees: "worktrees",
        })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(decoded => ensures workspace_victim_decoding(agents, worktrees, decoded)))]
pub fn decoded_victims<A, W>(agents: Option<A>, worktrees: Option<W>) -> Option<(A, W)> {
    match (agents, worktrees) {
        (Some(agents), Some(worktrees)) => Some((agents, worktrees)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ORIGIN_FIELD: &str = "admitted_fence";

#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures workspace_origin_presence(document, present)))]
pub fn origin_present(document: Option<bool>) -> bool {
    match document {
        Some(present) => present,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures workspace_origin_field(field)))]
pub fn origin_field() -> &'static str {
    ORIGIN_FIELD
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceCursor<'a> {
    pub conjunction: &'static str,
    pub alternatives: &'static str,
    pub ready_field: &'static str,
    pub id_field: &'static str,
    pub later: &'static str,
    pub ready_at: &'a str,
    pub workspace: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_cursor_filter(ready_at, workspace, plan)))]
pub fn cursor_filter<'a>(ready_at: &'a str, workspace: &'a str) -> WorkspaceCursor<'a> {
    WorkspaceCursor {
        conjunction: "$and",
        alternatives: "$or",
        ready_field: "work_ready_at",
        id_field: "_id",
        later: "$gt",
        ready_at,
        workspace,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentRead<'a> {
    pub id: (&'static str, &'a str),
    pub shard: (&'static str, i32),
    pub owner: (&'static str, &'a str),
    pub maintenance: (&'static str, &'static str, bool),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_parent_read(parent, shard, owner, plan)))]
pub fn parent_read<'a>(parent: &'a str, shard: u16, owner: &'a str) -> ParentRead<'a> {
    ParentRead {
        id: ("_id", parent),
        shard: ("shard_id", shard as i32),
        owner: ("owner", owner),
        maintenance: ("ledger_maintenance", "$exists", false),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentLock<'a> {
    pub read: ParentRead<'a>,
    pub revision: (&'static str, i64),
    pub shard_expression: &'static str,
    pub exact: &'static str,
    pub stored_shard: &'static str,
    pub conjunction: &'static str,
    pub update: &'static str,
    pub fence: (&'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_parent_lock(read, revision, plan)))]
pub fn parent_lock(read: ParentRead<'_>, revision: i64) -> ParentLock<'_> {
    ParentLock {
        read,
        revision: ("revision", revision),
        shard_expression: "$expr",
        exact: "$eq",
        stored_shard: "$shard_id",
        conjunction: "$and",
        update: "$inc",
        fence: ("runtime_writer_claim_fence", 1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claim_error(transient, reported, result)))]
pub fn claim_error<E>(transient: bool, reported: E) -> Result<(), E> {
    if transient {
        Ok(())
    } else {
        Err(reported)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ClaimPath {
    Creation(PreparingWorkspace),
    Removal,
}

/// Witness that the numbered claim was routed from a Preparing Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PreparingWorkspace(());

#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures workspace_claim_path(status, path)))]
pub fn claim_path(status: WorkspaceStatus) -> ClaimPath {
    if matches!(status, WorkspaceStatus::Preparing) {
        ClaimPath::Creation(PreparingWorkspace(()))
    } else {
        ClaimPath::Removal
    }
}

// Rule — Use the Preparing witness and carry the exact persisted inputs to the creation probe.
#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures workspace_preparing_probe_input(operation_present, resolved_commit_present, prepare_recovery_present, attempts, staged_work_fence, binding_matches, input)))]
pub fn preparing_probe_input(
    _: PreparingWorkspace,
    operation_present: bool,
    resolved_commit_present: bool,
    prepare_recovery_present: bool,
    attempts: u32,
    staged_work_fence: u64,
    binding_matches: Option<bool>,
) -> WorkspaceProbe {
    WorkspaceProbe {
        operation_present,
        preparing: true,
        resolved_commit_present,
        prepare_recovery_present,
        attempts,
        custody: ProbeCustody::Mongo {
            staged_work_fence,
            binding_matches,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claim_input(observed, result)))]
pub fn claim_input<T>(observed: Option<T>) -> Result<T, ()> {
    match observed {
        Some(value) => Ok(value),
        None => Err(()),
    }
}
