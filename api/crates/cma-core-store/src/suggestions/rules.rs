use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuggestionScope {
    pub turn: u64,
    pub answer: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SuggestionLookup<'a> {
    pub owner_field: &'static str,
    pub owner: &'a str,
    pub agent_field: &'static str,
    pub agent: &'a str,
    pub answer_field: &'static str,
    pub answer: i64,
    pub strategy_field: &'static str,
    pub strategy: &'a str,
}

// Rule — Select the persisted suggestion for this owner, Agent, answer and strategy.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures suggestion_lookup_rule(owner, agent, requested, strategy, plan)))]
pub fn suggestion_lookup<'a>(
    owner: &'a str,
    agent: &'a str,
    requested: SuggestionScope,
    strategy: &'a str,
) -> SuggestionLookup<'a> {
    let answer = suggestion_signed(requested.answer);
    SuggestionLookup {
        owner_field: "owner",
        owner,
        agent_field: "agent_id",
        agent,
        answer_field: "answer_sequence",
        answer,
        strategy_field: "version",
        strategy,
    }
}

// Rule — A decoded suggestion must match both coordinates of the requested answer.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures suggestion_scope_rule(stored, requested, matched)))]
pub fn suggestion_scope_matches(stored: SuggestionScope, requested: SuggestionScope) -> bool {
    stored.turn == requested.turn && stored.answer == requested.answer
}

// Rule — The existing BSON coordinates preserve all bits of the unsigned input.
#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures suggestion_signed_rule(value, signed)))]
pub fn suggestion_signed(value: u64) -> i64 {
    if value <= i64::MAX as u64 {
        value as i64
    } else {
        let low_bits = value - (i64::MAX as u64 + 1);
        i64::MIN + low_bits as i64
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SuggestionDocumentCoordinates {
    pub answer: i64,
    pub created_at_ms: i64,
    pub deadline_ms: Option<i64>,
}

// Rule — Project the original answer and creation time, and preserve whether a deadline was set.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures suggestion_document_coordinates_rule(answer, created_at_ms, deadline_ms, plan)))]
pub fn suggestion_document_coordinates(
    answer: u64,
    created_at_ms: u64,
    deadline_ms: Option<u64>,
) -> SuggestionDocumentCoordinates {
    SuggestionDocumentCoordinates {
        answer: suggestion_signed(answer),
        created_at_ms: suggestion_signed(created_at_ms),
        deadline_ms: match deadline_ms {
            Some(deadline) => Some(suggestion_signed(deadline)),
            None => None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentFenceRefusal {
    InvalidRevision,
    MissingGeneration,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentFencePredicate<'a, D> {
    Text(&'a str),
    Revision(i64),
    Schema(D),
    Exists(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentFencePlan<'a, D> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub predicate: [(&'static str, ParentFencePredicate<'a, D>); 10],
    pub increment_field: &'static str,
    pub increment: i64,
}

// Rule — Fence the active parent at its captured revision and generation before completing a suggestion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_parent_fence_rule(sandbox, owner, revision, generation, versions, result)))]
pub fn suggestion_parent_fence<'a, D>(
    sandbox: &'a str,
    owner: &'a str,
    revision: u64,
    generation: Option<u64>,
    versions: D,
) -> Result<ParentFencePlan<'a, D>, ParentFenceRefusal> {
    use ParentFencePredicate::{Exists, Revision, Schema, Text};

    if revision > i64::MAX as u64 {
        return Err(ParentFenceRefusal::InvalidRevision);
    }
    let Some(generation) = generation else {
        return Err(ParentFenceRefusal::MissingGeneration);
    };
    let revision = revision as i64;
    Ok(ParentFencePlan {
        sandbox,
        generation,
        predicate: [
            ("record.id", Text(sandbox)),
            ("document_schema_version", Schema(versions)),
            ("owner", Text(owner)),
            ("record.owner", Text(owner)),
            ("status", Text("active")),
            ("record.status", Text("active")),
            ("revision", Revision(revision)),
            ("record.revision", Revision(revision)),
            ("ledger_maintenance", Exists(false)),
            ("channel_reuse_cleanup_execution", Exists(false)),
        ],
        increment_field: "suggestion_completion_fence",
        increment: 1,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Claimable<'a> {
    pub strategy: &'a str,
    pub waiting: &'static str,
    pub held: &'static str,
    pub ended_by: i64,
}

// Rule — A worker looks for waiting suggestions of this strategy, and for held ones whose deadline has passed.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures claimable_rule(strategy, now_ms, due)))]
pub fn claimable(strategy: &str, now_ms: u64) -> Claimable<'_> {
    Claimable {
        strategy,
        waiting: "pending",
        held: "running",
        ended_by: suggestion_signed(now_ms),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimOwners {
    Everyone,
    Nobody,
    Listed,
}

// Rule — No selection admits every owner, and an empty selection admits none.
#[cfg_attr(verus_keep_ghost, verus_spec(owners => ensures claim_owners_rule(selection, owners)))]
pub fn claim_owners(selection: Option<usize>) -> ClaimOwners {
    match selection {
        None => ClaimOwners::Everyone,
        Some(0) => ClaimOwners::Nobody,
        Some(_) => ClaimOwners::Listed,
    }
}

// Rule — A repeated claim stays with the suggestion that it selected first.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures claim_selection_rule(selected, found, row)))]
pub fn claim_selection<T>(selected: Option<T>, found: T) -> T {
    match selected {
        Some(first) => first,
        None => found,
    }
}

/// How one transaction over a suggestion ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuggestionEnd<T, D, E> {
    /// There was nothing to write. The error says that the transaction could not be ended.
    Kept { unaborted: Option<E> },
    /// The stored rows refuse the write.
    Refused(D),
    /// A command failed. A transient failure has ended its transaction without a write.
    Driver { transient: bool, error: E },
    /// The commit was sent, with what it stores.
    Sent(T, CommitResolution<E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SuggestionNext<T, D, E> {
    /// What is stored now, or nothing.
    Answer(Option<T>),
    Refuse(D),
    Unavailable(E),
    Again,
}

// Rule — Only an acknowledged commit is an answer. A transaction is repeated only after it is known to have written nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures suggestion_next_rule(end, next)))]
pub fn suggestion_next<T, D, E>(end: SuggestionEnd<T, D, E>) -> SuggestionNext<T, D, E> {
    match end {
        SuggestionEnd::Kept { unaborted: None } => SuggestionNext::Answer(None),
        SuggestionEnd::Kept {
            unaborted: Some(error),
        } => SuggestionNext::Unavailable(error),
        SuggestionEnd::Refused(refusal) => SuggestionNext::Refuse(refusal),
        SuggestionEnd::Driver { transient, error } => {
            if transient {
                SuggestionNext::Again
            } else {
                SuggestionNext::Unavailable(error)
            }
        }
        SuggestionEnd::Sent(stored, resolution) => match resolution {
            CommitResolution::Committed => SuggestionNext::Answer(Some(stored)),
            CommitResolution::Retry(_) => SuggestionNext::Again,
            CommitResolution::Unknown(error) | CommitResolution::Failed(error) => {
                SuggestionNext::Unavailable(error)
            }
        },
    }
}

// Rule — A result belongs only to the exact claim that still runs.
#[cfg_attr(verus_keep_ghost, verus_spec(claimed => ensures suggestion_still_claimed_rule(running, same, claimed)))]
pub fn suggestion_still_claimed(running: bool, same: bool) -> bool {
    running && same
}

// Rule — Fence the Agent at its read revision and generation. Without a generation nothing is written.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures suggestion_agent_fence_rule(revision, generation, fence)))]
pub fn suggestion_agent_fence(
    revision: u64,
    generation: Option<u64>,
) -> Result<(i64, u64), ParentFenceRefusal> {
    if revision > i64::MAX as u64 {
        return Err(ParentFenceRefusal::InvalidRevision);
    }
    match generation {
        Some(generation) => Ok((revision as i64, generation)),
        None => Err(ParentFenceRefusal::MissingGeneration),
    }
}

// Rule — Only a ready result with its replies is published under the fence of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_has_result_rule(ready, set, result)))]
pub fn suggestion_has_result(ready: bool, set: bool) -> bool {
    ready && set
}
