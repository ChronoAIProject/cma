//! What a startup makes of one attempt to write, and of the read-back when its commit stays unknown.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_log_segments::startup_failure::scope_answer::rules::ScopeAnswer;
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::Confirmed;

/// A confirmed step carries what it wrote. A refusal carries nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(carried =>
    ensures startup_confirmed_value_rule(confirmed, value, carried),
))]
pub fn with_value<T>(confirmed: Confirmed<()>, value: T) -> Confirmed<T> {
    match confirmed {
        Confirmed::Applied(()) => Confirmed::Applied(value),
        Confirmed::Replayed(()) => Confirmed::Replayed(value),
        Confirmed::StaleFence => Confirmed::StaleFence,
        Confirmed::Superseded => Confirmed::Superseded,
    }
}

/// The end of a write that starts no other attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Settled<T, D> {
    Committed(T),
    /// The write applied, but its operation was no longer current. Nothing was kept.
    Lapsed,
    /// The write refused itself. Nothing was kept.
    Known(Confirmed<()>),
    /// The write may be stored. Only a read-back can tell.
    Unknown(T, Option<D>),
}

/// How an attempt ends its transaction after the write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WriteEnd<T, D, E> {
    Commit(T),
    /// Abort first. No result means that another attempt may start.
    Abort(Result<Option<Settled<T, D>>, E>),
}

/// Only an applied write of a current operation is committed. Only a transient error starts again.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires written matches Err(error) ==> crate::rules::answers_one_result_to(transient, &error),
    ensures startup_write_end_rule(written, transient, end),
))]
pub fn write_end<T, D, E>(
    written: Result<Confirmed<T>, E>,
    transient: impl FnOnce(&E) -> bool,
) -> ScopeAnswer<WriteEnd<T, D, E>> {
    let known = match written {
        Ok(Confirmed::Applied(written)) => {
            return ScopeAnswer::IfCurrent {
                current: WriteEnd::Commit(written),
                lapsed: WriteEnd::Abort(Ok(Some(Settled::Lapsed))),
            };
        }
        Ok(Confirmed::Replayed(_)) => Confirmed::Replayed(()),
        Ok(Confirmed::StaleFence) => Confirmed::StaleFence,
        Ok(Confirmed::Superseded) => Confirmed::Superseded,
        Err(error) => {
            if transient(&error) {
                return ScopeAnswer::Final(WriteEnd::Abort(Ok(None)));
            }
            return ScopeAnswer::Final(WriteEnd::Abort(Err(error)));
        }
    };
    ScopeAnswer::Final(WriteEnd::Abort(Ok(Some(Settled::Known(known)))))
}

/// A commit without an answer is as unknown as one that MongoDB calls unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures startup_commit_end_rule(written, commit, end),
))]
pub fn commit_end<T, D>(
    written: T,
    commit: Option<CommitResolution<D>>,
) -> Result<Option<Settled<T, D>>, D> {
    match commit {
        Some(CommitResolution::Committed) => Ok(Some(Settled::Committed(written))),
        Some(CommitResolution::Retry(_)) => Ok(None),
        Some(CommitResolution::Unknown(error)) => Ok(Some(Settled::Unknown(written, Some(error)))),
        Some(CommitResolution::Failed(error)) => Err(error),
        None => Ok(Some(Settled::Unknown(written, None))),
    }
}

/// Without a read-back a commit needs an answer. Only an aborted one may start again.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures startup_final_commit_rule(commit, end),
))]
pub fn final_commit<D>(commit: CommitResolution<D>) -> Result<bool, D> {
    match commit {
        CommitResolution::Committed => Ok(true),
        CommitResolution::Retry(_) => Ok(false),
        CommitResolution::Unknown(error) | CommitResolution::Failed(error) => Err(error),
    }
}

/// What a read-back found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Seen<T, D> {
    /// The write is stored, and the majority confirmed what was read.
    Stored(T),
    /// The Agent belongs to another operation.
    Known(Confirmed<()>),
    Absent,
    /// The deadline ended the read.
    Expired,
    /// The write was read, but the end of that transaction is not confirmed.
    Unconfirmed(Option<D>),
}

/// How a read-back ends its transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReadEnd<T, D, E> {
    Commit(T),
    Abort(Result<Seen<T, D>, E>),
}

/// Only a stored write is confirmed by a commit.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures startup_read_end_rule(read, end),
))]
pub fn read_end<T, D, E>(read: Result<Option<Confirmed<T>>, E>) -> ReadEnd<T, D, E> {
    ReadEnd::Abort(match read {
        Ok(Some(Confirmed::Replayed(stored))) => return ReadEnd::Commit(stored),
        Ok(Some(Confirmed::Applied(_))) => Ok(Seen::Known(Confirmed::Applied(()))),
        Ok(Some(Confirmed::StaleFence)) => Ok(Seen::Known(Confirmed::StaleFence)),
        Ok(Some(Confirmed::Superseded)) => Ok(Seen::Known(Confirmed::Superseded)),
        Ok(None) => Ok(Seen::Absent),
        Err(error) => Err(error),
    })
}

/// A read counts only when its own transaction is confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(seen =>
    ensures startup_read_commit_rule(stored, commit, seen),
))]
pub fn read_commit<T, D>(stored: T, commit: Option<CommitResolution<D>>) -> Seen<T, D> {
    match commit {
        Some(CommitResolution::Committed) => Seen::Stored(stored),
        Some(
            CommitResolution::Retry(error)
            | CommitResolution::Unknown(error)
            | CommitResolution::Failed(error),
        ) => Seen::Unconfirmed(Some(error)),
        None => Seen::Unconfirmed(None),
    }
}

/// What the end of a failed startup answers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailedAnswer {
    Known(Confirmed<()>),
    ReadBack { commit_unknown: bool },
}

/// A failure that another operation overtook may be stored already, as well as an unknown one.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_failed_answer_rule(settled, answer),
))]
pub fn failed_answer<D>(settled: Settled<(), D>) -> FailedAnswer {
    match settled {
        Settled::Committed(()) => FailedAnswer::Known(Confirmed::Applied(())),
        Settled::Lapsed => FailedAnswer::Known(Confirmed::Superseded),
        Settled::Known(Confirmed::Superseded) => FailedAnswer::ReadBack {
            commit_unknown: false,
        },
        Settled::Known(known) => FailedAnswer::Known(known),
        Settled::Unknown((), _) => FailedAnswer::ReadBack {
            commit_unknown: true,
        },
    }
}

/// The errors of a read-back without an answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unanswered<E> {
    /// No commit was sent. The caller may start again.
    pub conflict: E,
    /// The commit may be stored.
    pub unconfirmed: E,
}

/// An unknown commit never becomes a refusal because its failure was not found.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_failed_read_rule(seen, commit_unknown, unanswered, answer),
))]
pub fn failed_read<D, E>(
    seen: Seen<(), D>,
    commit_unknown: bool,
    unanswered: Unanswered<E>,
) -> ScopeAnswer<Result<Confirmed<()>, E>> {
    ScopeAnswer::Final(match seen {
        Seen::Stored(()) => {
            return ScopeAnswer::IfCurrent {
                current: Ok(Confirmed::Replayed(())),
                lapsed: Ok(Confirmed::Superseded),
            };
        }
        Seen::Known(known) => Ok(known),
        Seen::Absent if !commit_unknown => Ok(Confirmed::Superseded),
        Seen::Expired if !commit_unknown => Err(unanswered.conflict),
        Seen::Absent | Seen::Expired | Seen::Unconfirmed(_) => Err(unanswered.unconfirmed),
    })
}

/// What a caller may do with the Purge that it wanted to reserve.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reserved<T> {
    Send(T),
    Nothing,
    ReadBack(T),
}

/// A Purge is sent only with a stored reservation and only while its operation is current.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_reserved_answer_rule(settled, answer),
))]
pub fn reserved_answer<T, D>(settled: Settled<T, D>) -> ScopeAnswer<Reserved<T>> {
    match settled {
        Settled::Committed(stored) => ScopeAnswer::IfCurrent {
            current: Reserved::Send(stored),
            lapsed: Reserved::Nothing,
        },
        Settled::Lapsed | Settled::Known(_) => ScopeAnswer::Final(Reserved::Nothing),
        Settled::Unknown(sent, _) => ScopeAnswer::Final(Reserved::ReadBack(sent)),
    }
}

/// An unknown reservation permits a Purge only when it was read back. No answer stays an error.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_reserved_read_rule(seen, answer),
))]
pub fn reserved_read<T, D>(seen: Seen<T, D>) -> ScopeAnswer<Option<Option<T>>> {
    match seen {
        Seen::Stored(stored) => ScopeAnswer::IfCurrent {
            current: Some(Some(stored)),
            lapsed: Some(None),
        },
        Seen::Known(_) => ScopeAnswer::Final(Some(None)),
        Seen::Absent | Seen::Expired | Seen::Unconfirmed(_) => ScopeAnswer::Final(None),
    }
}

/// A hold answers with its own write, and only an unknown one is read back.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_held_answer_rule(settled, answer),
))]
pub fn held_answer<T, D>(settled: Settled<T, D>) -> Result<Confirmed<()>, (T, Option<D>)> {
    match settled {
        Settled::Committed(_) => Ok(Confirmed::Applied(())),
        Settled::Lapsed => Ok(Confirmed::Superseded),
        Settled::Known(known) => Ok(known),
        Settled::Unknown(expected, error) => Err((expected, error)),
    }
}

/// A hold that was not found leaves the answer to its caller.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures startup_held_read_rule(seen, answer),
))]
pub fn held_read<D>(seen: Seen<(), D>) -> ScopeAnswer<Result<Option<Confirmed<()>>, D>> {
    ScopeAnswer::Final(match seen {
        Seen::Stored(()) => {
            return ScopeAnswer::IfCurrent {
                current: Ok(Some(Confirmed::Replayed(()))),
                lapsed: Ok(Some(Confirmed::Superseded)),
            };
        }
        Seen::Known(known) => Ok(Some(known)),
        Seen::Absent | Seen::Expired | Seen::Unconfirmed(None) => Ok(None),
        Seen::Unconfirmed(Some(error)) => Err(error),
    })
}

// Rule — An attempt starts only after its whole wait, and only while time is left before the deadline. At the deadline itself none is left.
#[cfg_attr(verus_keep_ghost, verus_spec(starts => ensures startup_attempt_turn_rule(left_ns, starts)))]
pub fn attempt_starts(left_ns: Option<u128>) -> bool {
    match left_ns {
        Some(left) => left > 0,
        None => false,
    }
}

/// What a call under the deadline leaves of its session.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepStage<T, E> {
    /// The call ended in time, and its result is settled by the caller.
    Ended(T),
    /// The driver refused the call. Nothing is left to clean up.
    Disarm(E),
    /// The call may still run. Its session belongs to the cleanup.
    Quarantine,
}

// Rule — A call that the deadline ended hands its session to the cleanup. A refused call leaves none, and every other result goes on unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures startup_step_stage_rule(answer, stage)))]
pub fn step_stage<T, E>(answer: Option<Result<T, E>>) -> StepStage<T, E> {
    match answer {
        Some(Ok(ended)) => StepStage::Ended(ended),
        Some(Err(error)) => StepStage::Disarm(error),
        None => StepStage::Quarantine,
    }
}
