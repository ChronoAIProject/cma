//! Exact Workspace removal evidence shape and conservative origin detection.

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
