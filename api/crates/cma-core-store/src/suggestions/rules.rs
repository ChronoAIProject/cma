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
    let answer = if requested.answer <= i64::MAX as u64 {
        requested.answer as i64
    } else {
        let low_bits = requested.answer - (i64::MAX as u64 + 1);
        i64::MIN + low_bits as i64
    };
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
