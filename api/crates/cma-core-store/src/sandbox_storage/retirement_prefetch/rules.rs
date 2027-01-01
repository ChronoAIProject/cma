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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondSandbox;

/// Rule — Without a row there is nothing to retire. A second row is corrupt, so neither row is used.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires second ==> first is Some,
    ensures single_prefetch_row_rule(first, second, result)
))]
pub fn single_prefetch_row<R>(first: Option<R>, second: bool) -> Result<Option<R>, SecondSandbox> {
    if second {
        return Err(SecondSandbox);
    }
    Ok(first)
}

/// The optional lookups of one request. The claim is looked up together with the deletions of its account.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestedLookups<C> {
    pub claim_and_account: Option<C>,
    pub segmented: bool,
    pub active_proofs: bool,
}

/// Rule — A claimed request looks up its own claim and account. Active proofs are read only with the segments.
#[cfg_attr(verus_keep_ghost, verus_spec(requested => ensures requested_lookups_rule(claim, segmented, active_proofs, requested)))]
pub fn requested_lookups<C>(
    claim: Option<C>,
    segmented: bool,
    active_proofs: bool,
) -> RequestedLookups<C> {
    RequestedLookups {
        claim_and_account: claim,
        segmented,
        active_proofs: segmented && active_proofs,
    }
}

/// The claim row and the account verdict that a retirement continues with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimEvidence<R> {
    pub operation_claim: Option<R>,
    pub account_erasing: bool,
}

/// Rule — Any deletion row of the claimed account means that it is erasing. A request without a claim has neither.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures claim_evidence_rule(read, evidence)))]
pub fn claim_evidence<R, D>(read: Option<(Option<R>, Vec<D>)>) -> ClaimEvidence<R> {
    match read {
        Some((operation_claim, deletions)) => ClaimEvidence {
            operation_claim,
            account_erasing: !deletions.is_empty(),
        },
        None => ClaimEvidence {
            operation_claim: None,
            account_erasing: false,
        },
    }
}

/// The stored fields that identify a debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct MigratedDebt<'a> {
    pub id: Option<&'a str>,
    pub fence: Option<i64>,
    pub names_operation: bool,
    pub names_resource_id: bool,
    pub names_resource_kind: bool,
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
    named
        && stored == fence
        && !debt.names_operation
        && !debt.names_resource_id
        && !debt.names_resource_kind
}

/// Rule — A migrated debt is held when one of the rows is one, wherever it stands in the list.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures migrated_debt_held_rule(debts@, keys, fence, held)))]
pub fn migrated_debt_held(debts: &[MigratedDebt<'_>], keys: [&str; 3], fence: i64) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= debts.len(),
            forall |i: int| 0 <= i < index ==> migrated_debt_matches_rule(#[trigger] debts@[i], keys, fence, false),
        decreases debts.len() - index
    ))]
    while index < debts.len() {
        if migrated_debt_matches(debts[index], keys, fence) {
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — A corrupt audit applies only to the log incarnation that it names.
#[cfg_attr(verus_keep_ghost, verus_spec(applies => ensures prefetched_audit_applies_rule(stored, incarnation, applies)))]
pub fn prefetched_audit_applies(stored: Option<&str>, incarnation: &str) -> bool {
    match stored {
        Some(stored) => stored == incarnation,
        None => false,
    }
}

/// Rule — The first corrupt audit that names the requested incarnation is taken. Every row before it names another one or none.
#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures prefetched_audit_position_rule(stored@, incarnation, position)))]
pub fn prefetched_audit_position(stored: &[Option<&str>], incarnation: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= stored.len(),
            forall |i: int| 0 <= i < index ==> prefetched_audit_applies_rule(#[trigger] stored@[i], incarnation, false),
        decreases stored.len() - index
    ))]
    while index < stored.len() {
        if prefetched_audit_applies(stored[index], incarnation) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// One part of the batch, by whether it has the type that the pipeline writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchPart<T> {
    Missing,
    Expected(T),
    Other,
}

/// Rule — Only a part with the expected type is used. A missing part and another type are never read as empty.
#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures usable_part_rule(part, used)))]
pub fn usable_part<T>(part: BatchPart<T>) -> Option<T> {
    match part {
        BatchPart::Expected(value) => Some(value),
        _ => None,
    }
}

/// Rule — The first row of a list is taken. Without a row there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_row_rule(rows@, first)))]
pub fn first_row<R>(rows: Vec<R>) -> Option<R> {
    let mut rows = rows;
    if rows.is_empty() {
        None
    } else {
        Some(rows.swap_remove(0))
    }
}
