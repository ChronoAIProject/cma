//! What one append does without an Agent row of this version, and how its attempt ends.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use cma_kit_mongo::transactions::CommitResolution;

/// The two answers to an append without an Agent row of this version.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AbsentAgent<R> {
    /// The Agent is stored in another version.
    pub other_version: R,
    pub missing: R,
}

/// An Agent that is stored in another version is never reported as missing.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures append_absent_rule(stored, answers, refusal)))]
pub fn absent_refusal<R>(stored: bool, answers: AbsentAgent<R>) -> R {
    if stored {
        answers.other_version
    } else {
        answers.missing
    }
}

/// What one attempt did.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Attempted<T, C, R, D> {
    /// The append refused itself before the commit.
    Refused(R),
    /// The driver failed before the commit.
    Failed(D),
    /// The commit was sent. The session may know the time of its last answer.
    Sent(T, CommitResolution<D>, Option<C>),
}

/// How an append goes on after one attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppendEnd<T, C, R, D> {
    Stored(T),
    /// Nothing was kept. Another attempt may start.
    Again(D),
    /// The entry may be stored. Only a read at this time or later can tell.
    ReadBack(T, C, D),
    /// The entry may be stored, but no time is known for a read.
    Untimed(D),
    Refuse(R),
    Unavailable(D),
}

/// Another attempt starts only when nothing was kept. An unknown commit never starts one.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires attempted matches Attempted::Failed(error) ==> crate::rules::answers_one_result_to(transient, &error),
    ensures append_end_rule(attempted, transient, end),
))]
pub fn append_end<T, C, R, D>(
    attempted: Attempted<T, C, R, D>,
    transient: impl FnOnce(&D) -> bool,
) -> AppendEnd<T, C, R, D> {
    match attempted {
        Attempted::Refused(refusal) => AppendEnd::Refuse(refusal),
        Attempted::Failed(error) => {
            if transient(&error) {
                AppendEnd::Again(error)
            } else {
                AppendEnd::Unavailable(error)
            }
        }
        Attempted::Sent(entry, CommitResolution::Committed, _) => AppendEnd::Stored(entry),
        Attempted::Sent(_, CommitResolution::Retry(error), _) => AppendEnd::Again(error),
        Attempted::Sent(entry, CommitResolution::Unknown(error), at) => match at {
            Some(at) => AppendEnd::ReadBack(entry, at, error),
            None => AppendEnd::Untimed(error),
        },
        Attempted::Sent(_, CommitResolution::Failed(error), _) => AppendEnd::Unavailable(error),
    }
}
