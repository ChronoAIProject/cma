//! Exact compare-and-set requirements for an Agent admission's parents.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AdmissionParent {
    Workspace(i64),
    Sandbox,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentGuard<'a> {
    pub id: &'a str,
    pub schema: i64,
    pub revision: i64,
    pub cleanup_fields: [&'static str; 2],
    pub retirement_absent: bool,
    pub worktree: Option<i64>,
}

// Rule — Advance only the observed parent, with neither cleanup present. Workspaces also match their next Worktree number. Sandboxes additionally exclude a retirement action.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures admission_parent_guard_rule(id, schema, revision, parent, &guard)))]
pub fn parent_guard(
    id: &str,
    schema: i64,
    revision: i64,
    parent: AdmissionParent,
) -> ParentGuard<'_> {
    let (retirement_absent, worktree) = match parent {
        AdmissionParent::Workspace(number) => (false, Some(number)),
        AdmissionParent::Sandbox => (true, None),
    };
    ParentGuard {
        id,
        schema,
        revision,
        cleanup_fields: [
            "channel_reuse_cleanup_execution",
            "owned_workspace_cleanup_admission_v1",
        ],
        retirement_absent,
        worktree,
    }
}
