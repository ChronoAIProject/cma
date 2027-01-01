//! Which retained rows extend the lineage of an archived Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lineage_rules_spec.rs");

/// The most identities that one archive follows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LINEAGE_LIMIT: usize = 100_000;

// Rule — An archive follows at most the fixed number of identities.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures archive_lineage_size_rule(identities, allowed)
))]
pub fn archive_lineage_fits(identities: usize) -> bool {
    identities <= LINEAGE_LIMIT
}

// Rule — A retained row belongs to the lineage only when it names this Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures archive_lineage_sandbox_rule(stored, sandbox, same)
))]
pub fn archive_lineage_same_sandbox(stored: &str, sandbox: &str) -> bool {
    stored == sandbox
}

/// The Agent field of a retained row by its stored type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineageAgent {
    Missing,
    Null,
    Text,
    Other,
}

/// What a retained row adds to the lineage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineageStep {
    Take,
    Skip,
    Refuse,
}

// Rule — A named Agent is taken. A row without one is skipped only where the Agent is optional.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures archive_lineage_agent_rule(agent, required, step)
))]
pub fn archive_lineage_agent(agent: LineageAgent, required: bool) -> LineageStep {
    match agent {
        LineageAgent::Text => LineageStep::Take,
        LineageAgent::Missing | LineageAgent::Null => {
            if required {
                LineageStep::Refuse
            } else {
                LineageStep::Skip
            }
        }
        LineageAgent::Other => LineageStep::Refuse,
    }
}

// Rule — A creation entry binds its Agent only as the first entry of a known Workspace and a known Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(binds =>
    ensures archive_lineage_creation_rule(sequence, workspace, worktree, binds)
))]
pub fn archive_lineage_creation_binds(sequence: u64, workspace: bool, worktree: bool) -> bool {
    sequence == 1 && workspace && worktree
}
