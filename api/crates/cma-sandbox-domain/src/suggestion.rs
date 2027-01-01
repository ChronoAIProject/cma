//! When a suggestion may be generated, and which result of it a reader sees.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suggestion_spec.rs");

/// A suggestion that waits longer than this answers a question of the past.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SUGGESTION_AGE_MS: u64 = 120_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionState {
    Pending,
    Running,
    /// Every state that no claim changes.
    Settled,
}

/// A stored suggestion that a worker wants to generate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SuggestionClaim {
    pub state: SuggestionState,
    pub deadline_ms: Option<u64>,
    pub created_at_ms: u64,
    /// Whether the answer is still the last one of its Agent.
    pub current: bool,
    /// Whether this application generates this kind of suggestion.
    pub supported: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionStep {
    /// Leave the suggestion as it is.
    Keep,
    /// The worker that held the suggestion did not finish in time.
    Interrupt,
    Expire,
    Generate,
}

/// Generate a waiting suggestion only while it is current, supported and fresh. A held one ends at its deadline and never runs again.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures suggestion_claim_rule(claim, now_ms, step)))]
pub fn suggestion_claim(claim: SuggestionClaim, now_ms: u64) -> SuggestionStep {
    match claim.state {
        SuggestionState::Settled => SuggestionStep::Keep,
        SuggestionState::Running => match claim.deadline_ms {
            Some(deadline) if deadline <= now_ms => SuggestionStep::Interrupt,
            _ => SuggestionStep::Keep,
        },
        SuggestionState::Pending => {
            let fresh =
                now_ms <= claim.created_at_ms || now_ms - claim.created_at_ms <= SUGGESTION_AGE_MS;
            if claim.current && claim.supported && fresh {
                SuggestionStep::Generate
            } else {
                SuggestionStep::Expire
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionResult {
    /// The answer is no longer the last one.
    Expired,
    /// Show the recorded state without replies.
    WithoutReplies,
    WithReplies,
}

/// Show replies only for a finished suggestion to the last answer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_result_rule(current, ready, result)))]
pub fn suggestion_result(current: bool, ready: bool) -> SuggestionResult {
    match (current, ready) {
        (false, _) => SuggestionResult::Expired,
        (true, false) => SuggestionResult::WithoutReplies,
        (true, true) => SuggestionResult::WithReplies,
    }
}
