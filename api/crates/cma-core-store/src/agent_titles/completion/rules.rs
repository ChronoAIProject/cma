//! Decisions of a title publication around its transaction.

use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_title_state::mutation::rules::{
    Effect, Source, TitleMutationData, TitleOutcomeData,
};
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleRequestRefusal {
    /// An automatic title never has the source of a user.
    UserSource,
    NoTime,
}

// Rule — An automatic title is generated or a fallback, and every title has a valid time. The source is refused first.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures title_request_refusal_rule(automatic, timed, refusal)))]
pub fn title_request_refusal(
    automatic: Option<Source>,
    timed: bool,
) -> Option<TitleRequestRefusal> {
    match (automatic, timed) {
        (Some(Source::User), _) => Some(TitleRequestRefusal::UserSource),
        (_, false) => Some(TitleRequestRefusal::NoTime),
        (_, true) => None,
    }
}

// Rule — Only an automatic title is bound to a claim, and it is bound to exactly its own.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures title_automatic_claim_rule(mutation, claim)))]
pub fn title_automatic_claim<I, T, C, S>(mutation: &TitleMutationData<I, T, C, S>) -> Option<&C> {
    match mutation {
        TitleMutationData::Automatic { claim, .. } => Some(claim),
        TitleMutationData::User { .. } => None,
    }
}

// Rule — Without its Agent an automatic title has not completed. A user title has no answer, because its Agent was named by the user.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures title_without_agent_rule(mutation, outcome)))]
pub fn title_without_agent<I, T, C, S, O>(
    mutation: &TitleMutationData<I, T, C, S>,
) -> Option<TitleOutcomeData<O>> {
    match mutation {
        TitleMutationData::Automatic { .. } => Some(TitleOutcomeData::Automatic(false)),
        TitleMutationData::User { .. } => None,
    }
}

// Rule — A deleted Agent takes no automatic title once its store retains provider effects.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures title_publication_ended_rule(mutation, status, effect, ended)))]
pub fn title_publication_ended<I, T, C, S>(
    mutation: &TitleMutationData<I, T, C, S>,
    status: AgentStatus,
    effect: Effect<'_>,
) -> bool {
    matches!(mutation, TitleMutationData::Automatic { .. })
        && matches!(status, AgentStatus::Deleted)
        && !matches!(effect, Effect::Legacy)
}

// Rule — An automatic title reports whether it has completed. Another answer is no completion.
#[cfg_attr(verus_keep_ghost, verus_spec(completed => ensures title_completed_rule(outcome, completed)))]
pub fn title_completed<O>(outcome: TitleOutcomeData<O>) -> bool {
    match outcome {
        TitleOutcomeData::Automatic(completed) => completed,
        TitleOutcomeData::User(_) => false,
    }
}

// Rule — A user title reports its own answer and never the one of an automatic title.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures title_chosen_rule(outcome, answer)))]
pub fn title_chosen<O>(outcome: TitleOutcomeData<O>) -> Option<O> {
    match outcome {
        TitleOutcomeData::Automatic(_) => None,
        TitleOutcomeData::User(answer) => Some(answer),
    }
}

/// What the title state keeps about one change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionMark<'a> {
    Claim {
        completed: bool,
    },
    Token {
        stored: Option<&'a str>,
        written: &'a str,
    },
}

// Rule — A title stands only with the same stored title and with its completed claim or its exact token.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures title_state_stands_rule(same_title, mark, stands)))]
pub fn title_state_stands(same_title: bool, mark: CompletionMark<'_>) -> bool {
    same_title
        && match mark {
            CompletionMark::Claim { completed } => completed,
            CompletionMark::Token { stored, written } => match stored {
                Some(stored) => stored == written,
                None => false,
            },
        }
}

/// The log row at the sequence of a title.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleEntryRead {
    Written,
    /// Another row holds the sequence of this title.
    Other,
    Missing,
}

// Rule — Only the same log row proves the title. Another row at its sequence is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures title_entry_read_rule(same_entry, read)))]
pub fn title_entry_read(same_entry: Option<bool>) -> TitleEntryRead {
    match same_entry {
        Some(true) => TitleEntryRead::Written,
        Some(false) => TitleEntryRead::Other,
        None => TitleEntryRead::Missing,
    }
}
