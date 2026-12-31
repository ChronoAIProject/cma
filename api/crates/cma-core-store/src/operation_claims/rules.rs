//! Interpret the exact stored outcome after an unacknowledged completion.

use cma_types::content_digest::order::compare;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletionEvidence<'a> {
    pub owner: Option<&'a str>,
    pub fingerprint: &'a [u8],
    pub outcome: Option<&'a [u8]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CompletionReplay {
    Confirmed,
    Missing,
    Replaced,
    MalformedFingerprint { width: usize },
    ChangedFingerprint,
    DifferentOutcome,
    Unfinished,
}

/// Confirm only the original owner, exact fingerprint and exact recorded bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_replay_rule(stored, owner, fingerprint, outcome, result)))]
pub fn completion_replay(
    stored: Option<CompletionEvidence<'_>>,
    owner: &str,
    fingerprint: &[u8],
    outcome: &[u8],
) -> CompletionReplay {
    let Some(stored) = stored else {
        return CompletionReplay::Missing;
    };
    let Some(stored_owner) = stored.owner else {
        return CompletionReplay::Replaced;
    };
    if stored_owner != owner {
        return CompletionReplay::Replaced;
    }
    if stored.fingerprint.len() != 32 {
        return CompletionReplay::MalformedFingerprint {
            width: stored.fingerprint.len(),
        };
    }
    if !same_bytes(stored.fingerprint, fingerprint) {
        return CompletionReplay::ChangedFingerprint;
    }
    match stored.outcome {
        None => CompletionReplay::Unfinished,
        Some(held) if same_bytes(held, outcome) => CompletionReplay::Confirmed,
        Some(_) => CompletionReplay::DifferentOutcome,
    }
}

/// Full equality of the bytes, including their length.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures outcome_bytes_rule(left, right, equal)))]
pub fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    let order = compare(left, right);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use cma_types::content_digest::order::{first_difference, lex_less, symbol};
        if left@ == right@ {
            assert forall|i: int| !#[trigger] first_difference(left@, right@, i) by {
                assert(symbol(left@, i) == symbol(right@, i));
            }
            assert(!lex_less(left@, right@));
        }
    }
    matches!(order, Ordering::Equal)
}
