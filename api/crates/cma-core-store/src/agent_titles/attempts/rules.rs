//! What follows one title transaction.

use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How one transaction ended: `S` is an answer without a write, `W` what was written, `E` the
/// refusal, `X` the error of a commit and `T` the time of its last operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleAttemptEnd<S, W, E, X, T> {
    /// Nothing was written.
    Settled(S),
    Refused(E),
    /// The driver failed before the commit.
    Driver {
        transient: bool,
    },
    /// The commit was sent.
    Sent {
        written: W,
        outcome: CommitResolution<X>,
        at: Option<T>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TitleAttemptNext<S, W, E, T> {
    Settled(S),
    Committed(W),
    Again,
    /// Read what was written at this time. Never write it again.
    Prove {
        written: W,
        at: T,
    },
    Refuse(E),
    Unavailable,
}

// Rule — Only an attempt that surely wrote nothing starts again. An unknown commit is read at its own time, and a refusal keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures title_attempt_next_rule(end, next)))]
pub fn title_attempt_next<S, W, E, X, T>(
    end: TitleAttemptEnd<S, W, E, X, T>,
) -> TitleAttemptNext<S, W, E, T> {
    match end {
        TitleAttemptEnd::Settled(answer) => TitleAttemptNext::Settled(answer),
        TitleAttemptEnd::Refused(error) => TitleAttemptNext::Refuse(error),
        TitleAttemptEnd::Driver { transient: true } => TitleAttemptNext::Again,
        TitleAttemptEnd::Driver { transient: false } => TitleAttemptNext::Unavailable,
        TitleAttemptEnd::Sent {
            written,
            outcome,
            at,
        } => match (outcome, at) {
            (CommitResolution::Committed, _) => TitleAttemptNext::Committed(written),
            (CommitResolution::Retry(_), _) => TitleAttemptNext::Again,
            (CommitResolution::Unknown(_), Some(at)) => TitleAttemptNext::Prove { written, at },
            (CommitResolution::Unknown(_), None) | (CommitResolution::Failed(_), _) => {
                TitleAttemptNext::Unavailable
            }
        },
    }
}
