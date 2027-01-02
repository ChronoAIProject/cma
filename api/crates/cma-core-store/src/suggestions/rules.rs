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
#[derive(Clone, Copy)]
pub struct SuggestionIdentity<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub strategy: &'a str,
    pub scope: SuggestionScope,
}

// Rule — A stored suggestion may answer only the requested owner, Agent, strategy, turn and answer.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures suggestion_identity_rule(stored, requested, matched)))]
pub fn suggestion_identity_matches(
    stored: SuggestionIdentity<'_>,
    requested: SuggestionIdentity<'_>,
) -> bool {
    stored.owner == requested.owner
        && stored.agent == requested.agent
        && stored.strategy == requested.strategy
        && suggestion_scope_matches(stored.scope, requested.scope)
}
