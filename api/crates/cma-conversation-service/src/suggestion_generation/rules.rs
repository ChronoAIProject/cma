//! Completion is determined by the same response that supplies its usage and candidate text.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuggestionReply<T, U, F> {
    Response {
        usage: U,
        candidates: Option<Vec<T>>,
    },
    Failure(F),
    Timeout,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum SuggestionPlan<T, U, F> {
    Ready { usage: U, items: Vec<T> },
    Empty(U),
    Invalid(U),
    Failed(F),
    TimedOut,
}

// Rule — Only nonempty accepted text becomes a reply set. Provider usage survives invalid and empty text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_result_rule(reply, result)))]
pub fn suggestion_result<T, U, F>(reply: SuggestionReply<T, U, F>) -> SuggestionPlan<T, U, F> {
    match reply {
        SuggestionReply::Response {
            usage,
            candidates: Some(items),
        } => {
            if items.is_empty() {
                SuggestionPlan::Empty(usage)
            } else {
                SuggestionPlan::Ready { usage, items }
            }
        }
        SuggestionReply::Response {
            usage,
            candidates: None,
        } => SuggestionPlan::Invalid(usage),
        SuggestionReply::Failure(failure) => SuggestionPlan::Failed(failure),
        SuggestionReply::Timeout => SuggestionPlan::TimedOut,
    }
}

// Rule — The stored rank is the zero-based position of the accepted candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_rank_rule(position, result)))]
pub fn suggestion_rank(position: usize) -> u32 {
    (position as u64 % 4_294_967_296) as u32
}

// Rule — The observation retains the elapsed milliseconds as the same low 64 bits as the existing store.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_elapsed_rule(millis, result)))]
pub fn suggestion_elapsed(millis: u128) -> u64 {
    (millis % 18_446_744_073_709_551_616) as u64
}
