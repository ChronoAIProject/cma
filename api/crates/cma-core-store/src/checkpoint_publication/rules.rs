//! What follows one attempt to publish a checkpoint, and when it counts as committed.

use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A checkpoint record is read only with the known schema.
#[cfg_attr(verus_keep_ghost, verus_spec(known =>
    ensures checkpoint_schema_rule(version, known)
))]
pub fn checkpoint_schema_known(version: i64) -> bool {
    version == DOCUMENT_SCHEMA_VERSION
}

// Rule — A publication is confirmed only by its own Sandbox content together with its own checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures checkpoint_publication_confirmed_rule(sandbox_matches, checkpoint_matches, confirmed)
))]
pub fn checkpoint_publication_confirmed(
    sandbox_matches: bool,
    checkpoint_matches: Option<bool>,
) -> bool {
    let checkpoint = match checkpoint_matches {
        Some(matches) => matches,
        None => false,
    };
    sandbox_matches && checkpoint
}

/// How one attempt ended: `M` names members, `E` is a refusal, `X` a driver error, `T` the time of
/// the last operation and `W` what the attempt has written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointAttemptEnd<M, E, X, T, W> {
    /// These members must admit the write first. Nothing was written.
    NeedMembers(M),
    Refused(E),
    /// The driver failed before the commit.
    Driver {
        transient: bool,
        error: X,
    },
    /// The commit was sent.
    Sent {
        outcome: CommitResolution<X>,
        at: Option<T>,
        written: W,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointAttemptNext<M, E, X, T, W> {
    Published(W),
    Again(X),
    Admit(M),
    Refused(E),
    /// Read the publication at this time. Never write it again.
    Read {
        error: X,
        at: T,
        written: W,
    },
    /// The commit may stand, but no time names it.
    Unreadable(X),
    /// The attempt ended before its commit, so nothing was written.
    Unpublished(X),
    Unavailable(X),
}

// Rule — Only an attempt that surely wrote nothing starts again. An unknown commit is read at its own time and never written again. A failure before the commit is told apart from a failed commit, and only the writes of the sent attempt are published or read.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures checkpoint_attempt_next_rule(end, next)))]
pub fn checkpoint_attempt_next<M, E, X, T, W>(
    end: CheckpointAttemptEnd<M, E, X, T, W>,
) -> CheckpointAttemptNext<M, E, X, T, W> {
    match end {
        CheckpointAttemptEnd::NeedMembers(members) => CheckpointAttemptNext::Admit(members),
        CheckpointAttemptEnd::Refused(error) => CheckpointAttemptNext::Refused(error),
        CheckpointAttemptEnd::Driver { transient, error } => {
            if transient {
                CheckpointAttemptNext::Again(error)
            } else {
                CheckpointAttemptNext::Unpublished(error)
            }
        }
        CheckpointAttemptEnd::Sent {
            outcome,
            at,
            written,
        } => match (outcome, at) {
            (CommitResolution::Committed, _) => CheckpointAttemptNext::Published(written),
            (CommitResolution::Retry(error), _) => CheckpointAttemptNext::Again(error),
            (CommitResolution::Unknown(error), Some(at)) => {
                CheckpointAttemptNext::Read { error, at, written }
            }
            (CommitResolution::Unknown(error), None) => CheckpointAttemptNext::Unreadable(error),
            (CommitResolution::Failed(error), _) => CheckpointAttemptNext::Unavailable(error),
        },
    }
}

// Rule — An earlier publication explains a repeated key, and a conflict only for a checkpoint that waits for no Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(compared =>
    ensures checkpoint_refusal_compared_rule(duplicate, conflict, nonblocking, compared)
))]
pub fn checkpoint_refusal_compared(duplicate: bool, conflict: bool, nonblocking: bool) -> bool {
    duplicate || (nonblocking && conflict)
}

// Rule — Only a confirmed publication clears the original refusal. A readback error keeps its own value.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures checkpoint_refusal_answer_rule(refusal, stored, answer)
))]
pub fn checkpoint_refusal_answer<E>(refusal: E, stored: Result<bool, E>) -> Result<(), E> {
    match stored {
        Ok(true) => Ok(()),
        Ok(false) => Err(refusal),
        Err(error) => Err(error),
    }
}

// Rule — An archive is evicted only when the next history names it in neither place.
#[cfg_attr(verus_keep_ghost, verus_spec(evicted =>
    ensures checkpoint_archive_evicted_rule(held, latest, previous, evicted)
))]
pub fn checkpoint_archive_evicted(
    held: &str,
    latest: Option<&str>,
    previous: Option<&str>,
) -> bool {
    let newest = match latest {
        Some(kept) => kept == held,
        None => false,
    };
    let older = match previous {
        Some(kept) => kept == held,
        None => false,
    };
    !newest && !older
}

/// The place of an archive in the current history.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldArchive {
    Previous,
    Latest,
}

// Rule — The next history evicts exactly the archives of the current one that it names in neither place, the previous one before the latest one. A missing archive is never evicted.
#[cfg_attr(verus_keep_ghost, verus_spec(evicted =>
    ensures checkpoint_archives_evicted_rule(older, newer, latest, previous, evicted@)
))]
pub fn checkpoint_archives_evicted(
    older: Option<&str>,
    newer: Option<&str>,
    latest: Option<&str>,
    previous: Option<&str>,
) -> Vec<HeldArchive> {
    let older = match older {
        Some(held) => checkpoint_archive_evicted(held, latest, previous),
        None => false,
    };
    let newer = match newer {
        Some(held) => checkpoint_archive_evicted(held, latest, previous),
        None => false,
    };
    let mut evicted = Vec::new();
    if older {
        evicted.push(HeldArchive::Previous);
    }
    if newer {
        evicted.push(HeldArchive::Latest);
    }
    evicted
}
