//! Field routing and required evidence of one raw retirement prefetch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchField {
    Agents,
    Batch,
}

/// Rule — Only the exact Agents field is decoded as the retained Agent list.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures prefetch_batch_field_rule(name, field)))]
pub fn prefetch_batch_field(name: &str) -> BatchField {
    if name == "agents" {
        BatchField::Agents
    } else {
        BatchField::Batch
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentField {
    LogTails,
    Record,
}

/// Rule — Captured log tails stay raw. Every other field belongs to the Agent record.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures prefetch_agent_field_rule(name, field)))]
pub fn prefetch_agent_field(name: &str) -> AgentField {
    if name == "legacy_log_tail" {
        AgentField::LogTails
    } else {
        AgentField::Record
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingEvidence {
    AgentId,
    LogTails,
    Agents,
}

/// Rule — A captured Agent needs both values, and a missing ID is reported first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefetch_agent_evidence_rule(id, tails, result)))]
pub fn prefetch_agent_evidence<I, T>(
    id: Option<I>,
    tails: Option<T>,
) -> Result<(I, T), MissingEvidence> {
    let Some(id) = id else {
        return Err(MissingEvidence::AgentId);
    };
    let Some(tails) = tails else {
        return Err(MissingEvidence::LogTails);
    };
    Ok((id, tails))
}

/// Rule — A batch without its Agent list is refused, and an empty list is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefetch_batch_evidence_rule(agents, result)))]
pub fn prefetch_batch_evidence<A>(agents: Option<A>) -> Result<A, MissingEvidence> {
    match agents {
        Some(agents) => Ok(agents),
        None => Err(MissingEvidence::Agents),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREFETCH_AGENT_LIMIT: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREFETCH_UNFINISHED_COMMANDS_LIMIT: usize = 128;

/// The parts of a batch that are complete enough to replace later reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefetchScope {
    pub log_tails: bool,
    pub commands: bool,
    pub segmented: bool,
    pub active_proofs: bool,
}

/// Rule — A list that reached its limit can be cut off, so nothing that depends on it is used.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures prefetch_scope_rule(agents, commands, segmented, active_proofs, scope)))]
pub fn prefetch_scope(
    agents: usize,
    commands: usize,
    segmented: bool,
    active_proofs: bool,
) -> PrefetchScope {
    let complete = agents < PREFETCH_AGENT_LIMIT;
    PrefetchScope {
        log_tails: complete,
        commands: complete && commands < PREFETCH_UNFINISHED_COMMANDS_LIMIT,
        segmented: complete && segmented,
        active_proofs: complete && segmented && active_proofs,
    }
}

/// The stored fields that identify a debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct MigratedDebt<'a> {
    pub id: Option<&'a str>,
    pub fence: Option<i64>,
    pub names_operation: bool,
    pub names_resource: bool,
}

/// Rule — A migrated debt has one of the three expected IDs, the exact fence and no operation or resource of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures migrated_debt_matches_rule(debt, keys, fence, matches)))]
pub fn migrated_debt_matches(debt: MigratedDebt<'_>, keys: [&str; 3], fence: i64) -> bool {
    let Some(stored) = debt.fence else {
        return false;
    };
    let Some(id) = debt.id else {
        return false;
    };
    let named = id == keys[0] || id == keys[1] || id == keys[2];
    named && stored == fence && !debt.names_operation && !debt.names_resource
}

/// Rule — A corrupt audit applies only to the log incarnation that it names.
#[cfg_attr(verus_keep_ghost, verus_spec(applies => ensures prefetched_audit_applies_rule(stored, incarnation, applies)))]
pub fn prefetched_audit_applies(stored: Option<&str>, incarnation: &str) -> bool {
    match stored {
        Some(stored) => stored == incarnation,
        None => false,
    }
}
