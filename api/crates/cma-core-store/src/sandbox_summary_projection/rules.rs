//! Validate the shape and indexed mirrors of a lightweight Sandbox summary.

use crate::snapshot_agent_projection::rules::{
    projection_revision_matches, projection_text_matches,
};
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_full_root_rule(flag, result)))]
pub fn summary_uses_full_root(flag: Option<bool>) -> bool {
    matches!(flag, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SummaryShape {
    pub revision: u64,
    pub name_bytes: usize,
    pub has_name: bool,
    pub max_workspaces: u8,
    pub max_agents: u8,
    pub status: SandboxStatus,
    pub has_failure: bool,
    pub has_runtime: bool,
    pub has_retired_at: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_shape_rule(shape, result)))]
pub fn summary_shape_allowed(shape: SummaryShape) -> bool {
    shape.revision > 0
        && shape.has_name
        && shape.name_bytes <= 64
        && (1..=16).contains(&shape.max_workspaces)
        && (1..=16).contains(&shape.max_agents)
        && (matches!(shape.status, SandboxStatus::Failed) == shape.has_failure)
        && !(matches!(shape.status, SandboxStatus::Paused) && shape.has_runtime)
        && (matches!(shape.status, SandboxStatus::Retired) == shape.has_retired_at)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SummaryMirror<'a> {
    Null,
    Text(&'a str),
    Unusable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_nullable_rule(stored, expected, result)))]
pub fn summary_nullable_matches(stored: SummaryMirror<'_>, expected: Option<&str>) -> bool {
    match (stored, expected) {
        (SummaryMirror::Null, None) => true,
        (SummaryMirror::Text(stored), Some(expected)) => stored == expected,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_pending_rule(pending, has_lease, result)))]
pub fn summary_pending_matches(pending: Option<bool>, has_lease: bool) -> bool {
    matches!(pending, Some(true)) || (matches!(pending, Some(false)) && !has_lease)
}

/// A projected Sandbox beside the indexed fields of its row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SummaryRow<'a> {
    pub shape: SummaryShape,
    pub credential_valid: bool,
    pub created_at_read: bool,
    /// A runtime update waits for its turn. Only the full record shows it.
    pub update_parked: bool,
    pub expected: [&'a str; 6],
    pub observed: [Option<&'a str>; 6],
    pub stored_revision: Option<i64>,
    pub runtime_version_agrees: bool,
    pub retired_at_agrees: bool,
    pub pending: Option<bool>,
    pub has_lease: bool,
    pub lease_expiry_agrees: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_row_rule(row, result)))]
pub fn summary_row_accepted(row: SummaryRow<'_>) -> bool {
    summary_shape_allowed(row.shape)
        && row.credential_valid
        && row.created_at_read
        && !matches!(row.shape.status, SandboxStatus::Rotating)
        && !row.update_parked
        && projection_text_matches(row.expected, row.observed)
        && row.runtime_version_agrees
        && projection_revision_matches(row.shape.revision, row.stored_revision)
        && row.retired_at_agrees
        && summary_pending_matches(row.pending, row.has_lease)
        && row.lease_expiry_agrees
}
