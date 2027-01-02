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

/// Rule — Each missing value is reported under its own stored field name.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures missing_evidence_text_rule(missing, text)))]
pub fn missing_evidence_text(missing: MissingEvidence) -> &'static str {
    match missing {
        MissingEvidence::AgentId => "missing retirement prefetch agent _id",
        MissingEvidence::LogTails => "missing retirement prefetch legacy_log_tail",
        MissingEvidence::Agents => "missing retirement prefetch agents",
    }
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
#[derive(Clone, Copy)]
pub enum MigratedDebtFence {
    Int32(i32),
    Int64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MigratedDebtRow<'a> {
    pub fence: MigratedDebtFence,
    pub op_id_present: bool,
    pub resource_id_present: bool,
    pub resource_kind_present: bool,
    pub key: Option<&'a str>,
}

/// Rule — A migrated row occupies only its matching original fence and one of the three exact keys.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures migrated_debt_matches_rule(row, keys, fence, matches)))]
pub fn migrated_debt_matches(row: MigratedDebtRow<'_>, keys: [&str; 3], fence: i64) -> bool {
    let fence_matches = match row.fence {
        MigratedDebtFence::Int32(value) => value as i64 == fence,
        MigratedDebtFence::Int64(value) => value == fence,
        MigratedDebtFence::Other => return false,
    };
    if !fence_matches || row.op_id_present || row.resource_id_present || row.resource_kind_present {
        return false;
    }
    let Some(key) = row.key else {
        return false;
    };
    key == keys[0] || key == keys[1] || key == keys[2]
}
