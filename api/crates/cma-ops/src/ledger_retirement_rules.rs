use crate::decisions::{scan_token_has_control, LedgerWrite};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_retirement_rules_spec.rs");

/// A retirement observation accepts a named absolute output before opening MongoDB.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_output_path_rule(absolute, named, allowed)))]
pub fn retirement_output_path(absolute: bool, named: bool) -> bool {
    absolute && named
}

/// The encoded snapshot must fit before publication creates the output.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_output_size_rule(size, maximum, allowed)))]
pub fn retirement_output_size(size: usize, maximum: usize) -> bool {
    size <= maximum
}

/// Read only a nonempty Sandbox identifier of at most 256 UTF-8 bytes without control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_sandbox_rule(sandbox, allowed)))]
pub fn retirement_sandbox(sandbox: &str) -> bool {
    let bytes = sandbox.as_bytes().len();
    bytes != 0 && bytes <= 256 && !scan_token_has_control(sandbox)
}

/// The decoded Sandbox must have the original requested identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures retirement_sandbox_identity_rule(observed, expected, same)))]
pub fn retirement_sandbox_identity(observed: &str, expected: &str) -> bool {
    observed == expected
}

/// An unresolved quarantine marker always rules out the Agent observation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_agent_rule(quarantined, allowed)))]
pub fn retirement_agent(quarantined: bool) -> bool {
    !quarantined
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementSandboxQuery<'a> {
    pub collection: &'static str,
    pub key: &'static str,
    pub value: &'a str,
    pub max_seconds: u64,
}

/// Load the original Sandbox row by its exact MongoDB key.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_sandbox_query_rule(sandbox, plan)))]
pub fn retirement_sandbox_query(sandbox: &str) -> RetirementSandboxQuery<'_> {
    RetirementSandboxQuery {
        collection: "sandboxes",
        key: "_id",
        value: sandbox,
        max_seconds: 10,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementScope<'a> {
    Workspaces,
    Worktrees(&'a [String]),
    Agents(&'a [String]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementParent<'a> {
    pub keys: [&'static str; 2],
    pub ids: &'a [String],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementChildQuery<'a> {
    pub collection: &'static str,
    pub sandbox_keys: [&'static str; 2],
    pub sandbox: &'a str,
    pub parent: Option<RetirementParent<'a>>,
    pub sort_key: &'static str,
    pub sort_direction: i32,
    pub limit: i64,
    pub max_seconds: u64,
}

/// Include the physical Sandbox fields and matching parent fields in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_child_query_rule(sandbox, scope, capacity, plan)))]
pub fn retirement_child_query<'a>(
    sandbox: &'a str,
    scope: RetirementScope<'a>,
    capacity: u32,
) -> RetirementChildQuery<'a> {
    let (collection, parent) = match scope {
        RetirementScope::Workspaces => ("workspaces", None),
        RetirementScope::Worktrees(ids) => (
            "worktrees",
            Some(RetirementParent {
                keys: ["workspace_id", "record.workspace_id"],
                ids,
            }),
        ),
        RetirementScope::Agents(ids) => (
            "agents",
            Some(RetirementParent {
                keys: ["worktree_id", "record.worktree_id"],
                ids,
            }),
        ),
    };
    RetirementChildQuery {
        collection,
        sandbox_keys: ["sandbox_id", "record.sandbox_id"],
        sandbox,
        parent,
        sort_key: "_id",
        sort_direction: 1,
        limit: capacity as i64 + 1,
        max_seconds: 10,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementEffects {
    pub create_new: bool,
    pub output_mode: u32,
    pub observation_timeout_secs: u64,
    pub writes: [LedgerWrite; 3],
    pub incomplete_length: u64,
}

/// Bound observation and publish only a private file with durable bytes and directory entry.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_effects_rule(plan)))]
pub fn retirement_effects() -> RetirementEffects {
    RetirementEffects {
        create_new: true,
        output_mode: 0o600,
        observation_timeout_secs: 60,
        writes: [
            LedgerWrite::Bytes,
            LedgerWrite::FileSync,
            LedgerWrite::DirectorySync,
        ],
        incomplete_length: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementSummary<T> {
    pub format: &'static str,
    pub digest: T,
    pub source_digest: T,
    pub agents: u64,
    pub worktrees: u64,
    pub deleted_agents: usize,
    pub removed_worktrees: usize,
    pub apply_authority: bool,
    pub quiescence_verified: bool,
}

/// Summarize the observed evidence without granting authority or confirming quiescence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_summary_rule(digest, source_digest, agents, worktrees, deleted_agents, removed_worktrees, result)))]
pub fn retirement_summary<T>(
    digest: T,
    source_digest: T,
    agents: u64,
    worktrees: u64,
    deleted_agents: usize,
    removed_worktrees: usize,
) -> RetirementSummary<T> {
    RetirementSummary {
        format: "runtime-ledger-retirement-observation-summary-v1",
        digest,
        source_digest,
        agents,
        worktrees,
        deleted_agents,
        removed_worktrees,
        apply_authority: false,
        quiescence_verified: false,
    }
}

/// Rule — Start the supplied digest with no bytes charged to retirement evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures retirement_evidence_start_rule(digest, evidence)))]
pub fn retirement_evidence_start<T>(digest: T) -> (T, usize) {
    (digest, 0)
}
