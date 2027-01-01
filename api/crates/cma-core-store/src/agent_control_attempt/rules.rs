//! Decide how one transaction of an Agent control may run, what its end means and whether it is repeated.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The step of an Agent control that a transaction writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    RestartDispatch,
    RestartReady,
    RestartRollbackReserve,
    RestartRollbackSettle,
    Delete,
    OwnerStop,
}

/// An error of a transaction body. A fence error is a driver error of the ownership check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BodyError<D, E> {
    Domain(D),
    Driver(E),
    Fence(E),
}

/// What a transaction body leaves behind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Body<T, W> {
    Unchanged(T),
    Write(W),
}

/// The end of a control transaction that the caller has to act on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Completion<T, W, E, P> {
    Unchanged(T),
    Committed(W),
    Unknown {
        write: W,
        error: E,
        operation_time: Option<P>,
    },
}

/// One attempt of a control transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Attempt<T, W, D, E, P> {
    Finished(Result<Completion<T, W, E, P>, BodyError<D, E>>),
    Retry(BodyError<D, E>),
    UnconfirmedAbort(BodyError<D, E>),
    UnconfirmedCommit(Completion<T, W, E, P>),
}

/// What follows a transaction body.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BodyStep<T, W, D, E> {
    Commit(W),
    Leave(T),
    Abort(BodyError<D, E>),
}

/// The reply to a commit. A late reply carries the error that the caller reports for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommitReply<E> {
    Committed,
    Unknown(E),
    Retry(E),
    Failed(E),
    Late(E),
}

/// What the retry loop does after an attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Next<T, W, D, E, P> {
    Return(Result<Completion<T, W, E, P>, BodyError<D, E>>),
    Again(BodyError<D, E>),
}

// Rule — Every stage has its own fixed label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures control_stage_label_rule(stage, label)))]
pub fn stage_label(stage: Stage) -> &'static str {
    match stage {
        Stage::RestartDispatch => "restart_dispatch",
        Stage::RestartReady => "restart_ready",
        Stage::RestartRollbackReserve => "restart_rollback_reserve",
        Stage::RestartRollbackSettle => "restart_rollback_settle",
        Stage::Delete => "delete_settle",
        Stage::OwnerStop => "owner_stop_settle",
    }
}

// Rule — A Restart that still goes forward ends with its lease or its deadline, whichever is first. Every other stage may use its whole lease.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures control_stage_limit_rule(stage, lease_until_ms, deadline_at_ms, limit)))]
pub fn stage_limit(stage: Stage, lease_until_ms: i64, deadline_at_ms: i64) -> i64 {
    match stage {
        Stage::RestartDispatch | Stage::RestartReady => {
            if deadline_at_ms < lease_until_ms {
                deadline_at_ms
            } else {
                lease_until_ms
            }
        }
        Stage::RestartRollbackReserve
        | Stage::RestartRollbackSettle
        | Stage::Delete
        | Stage::OwnerStop => lease_until_ms,
    }
}

// Rule — A stage has the time until its limit, at most the longest time of one store call, and none after its limit.
#[cfg_attr(verus_keep_ghost, verus_spec(time => ensures control_stage_time_rule(limit_ms, now_ms, longest_ms, time)))]
pub fn stage_time(limit_ms: i64, now_ms: i64, longest_ms: u64) -> u64 {
    if limit_ms <= now_ms {
        return 0;
    }
    let left = (limit_ms as i128 - now_ms as i128) as u128;
    let greatest = i64::MAX as u128;
    let left = if left > greatest { greatest } else { left };
    if left < longest_ms as u128 {
        left as u64
    } else {
        longest_ms
    }
}

// Rule — Where Agents have owners, a control starts only under the authority for this exact Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_authority_rule(owned, authority, agent, result)))]
pub fn authority_accepted(owned: bool, authority: Option<&str>, agent: &str) -> bool {
    if !owned {
        return true;
    }
    match authority {
        Some(held) => held == agent,
        None => false,
    }
}

// Rule — A driver error stands behind a driver or a fence failure, never behind a domain refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures control_driver_error_rule(*error, source)))]
pub fn driver_error<D, E>(error: &BodyError<D, E>) -> Option<&E> {
    match error {
        BodyError::Domain(_) => None,
        BodyError::Driver(source) => Some(source),
        BodyError::Fence(source) => Some(source),
    }
}

// Rule — Only a write conflict of the driver lets a control run again. A domain refusal never does.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires control_conflict_known(*error, conflict),
        *error matches BodyError::Driver(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        *error matches BodyError::Fence(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
    ensures control_repeats_rule(*error, conflict, result),
))]
pub fn attempt_repeats<D, E, F: Fn(&E) -> bool>(error: &BodyError<D, E>, conflict: F) -> bool {
    match error {
        BodyError::Domain(_) => false,
        BodyError::Driver(source) => conflict(source),
        BodyError::Fence(source) => conflict(source),
    }
}

// Rule — A domain refusal is reported unchanged. A driver error and a fence error are converted by their own function.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        error matches BodyError::Driver(source) ==> driver.requires((source,)),
        error matches BodyError::Fence(source) ==> fence.requires((source,)),
        error matches BodyError::Driver(source) ==> forall |one: D, two: D| #[trigger] driver.ensures((source,), one) && #[trigger] driver.ensures((source,), two) ==> one == two,
        error matches BodyError::Fence(source) ==> forall |one: D, two: D| #[trigger] fence.ensures((source,), one) && #[trigger] fence.ensures((source,), two) ==> one == two,
    ensures control_reported_rule(error, driver, fence, result),
))]
pub fn reported_error<D, E, F: Fn(E) -> D, G: Fn(E) -> D>(
    error: BodyError<D, E>,
    driver: F,
    fence: G,
) -> D {
    match error {
        BodyError::Domain(refusal) => refusal,
        BodyError::Driver(source) => driver(source),
        BodyError::Fence(source) => fence(source),
    }
}

// Rule — A failed start is repeated only when the driver has confirmed its end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_failed_start_rule(error, confirmed, result)))]
pub fn failed_start<T, W, D, E, P>(
    error: BodyError<D, E>,
    confirmed: bool,
) -> Attempt<T, W, D, E, P> {
    if confirmed {
        Attempt::Retry(error)
    } else {
        Attempt::UnconfirmedAbort(error)
    }
}

// Rule — A write is committed only while the control is still live. A late body and a write that came too late are refused as a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures control_body_step_rule(outcome, live, late, step)))]
pub fn body_step<T, W, D, E>(
    outcome: Option<Result<Body<T, W>, BodyError<D, E>>>,
    live: bool,
    late: D,
) -> BodyStep<T, W, D, E> {
    match outcome {
        None => BodyStep::Abort(BodyError::Domain(late)),
        Some(Err(error)) => BodyStep::Abort(error),
        Some(Ok(Body::Unchanged(result))) => BodyStep::Leave(result),
        Some(Ok(Body::Write(write))) => {
            if live {
                BodyStep::Commit(write)
            } else {
                BodyStep::Abort(BodyError::Domain(late))
            }
        }
    }
}

// Rule — An unchanged result is final only when the transaction has ended. Otherwise its end is unconfirmed, with the error of the driver or, without a reply, a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt => ensures control_unchanged_rule(result, ended, late, attempt)))]
pub fn unchanged_attempt<T, W, D, E, P>(
    result: T,
    ended: Option<Result<(), E>>,
    late: D,
) -> Attempt<T, W, D, E, P> {
    match ended {
        Some(Ok(())) => Attempt::Finished(Ok(Completion::Unchanged(result))),
        Some(Err(error)) => Attempt::UnconfirmedAbort(BodyError::Driver(error)),
        None => Attempt::UnconfirmedAbort(BodyError::Domain(late)),
    }
}

// Rule — After a confirmed end, a write conflict runs again and every other error is final. Without a confirmed end nothing runs again.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt =>
    requires control_conflict_known(error, conflict),
        error matches BodyError::Driver(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
        error matches BodyError::Fence(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
    ensures control_aborted_rule(error, conflict, confirmed, attempt),
))]
pub fn aborted_attempt<T, W, D, E, P, F: Fn(&E) -> bool>(
    error: BodyError<D, E>,
    conflict: F,
    confirmed: bool,
) -> Attempt<T, W, D, E, P> {
    if !confirmed {
        Attempt::UnconfirmedAbort(error)
    } else if attempt_repeats(&error, conflict) {
        Attempt::Retry(error)
    } else {
        Attempt::Finished(Err(error))
    }
}

// Rule — A commit without an answer keeps the write for a later reading. Only a refused commit with a write conflict runs again.
#[cfg_attr(verus_keep_ghost, verus_spec(attempt =>
    requires reply matches CommitReply::Retry(source) ==> conflict.requires((&source,)),
        reply matches CommitReply::Retry(source) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&source,), yes) && conflict.ensures((&source,), !yes))),
    ensures control_committed_rule(write, reply, conflict, operation_time, attempt),
))]
pub fn committed_attempt<T, W, D, E, P, F: Fn(&E) -> bool>(
    write: W,
    reply: CommitReply<E>,
    conflict: F,
    operation_time: Option<P>,
) -> Attempt<T, W, D, E, P> {
    match reply {
        CommitReply::Committed => Attempt::Finished(Ok(Completion::Committed(write))),
        CommitReply::Unknown(error) => Attempt::Finished(Ok(Completion::Unknown {
            write,
            error,
            operation_time,
        })),
        CommitReply::Late(error) => Attempt::UnconfirmedCommit(Completion::Unknown {
            write,
            error,
            operation_time,
        }),
        CommitReply::Retry(error) => {
            if conflict(&error) {
                Attempt::Retry(BodyError::Driver(error))
            } else {
                Attempt::Finished(Err(BodyError::Driver(error)))
            }
        }
        CommitReply::Failed(error) => Attempt::Finished(Err(BodyError::Driver(error))),
    }
}

// Rule — An attempt frees its place only when the end of its transaction is known.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_settled_rule(*attempt, result)))]
pub fn attempt_settled<T, W, D, E, P>(attempt: &Attempt<T, W, D, E, P>) -> bool {
    match attempt {
        Attempt::Finished(_) => true,
        Attempt::Retry(_) => true,
        Attempt::UnconfirmedAbort(_) => false,
        Attempt::UnconfirmedCommit(_) => false,
    }
}

// Rule — Every end of an attempt has its own fixed label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures control_attempt_label_rule(*attempt, label)))]
pub fn attempt_label<T, W, D, E, P>(attempt: &Attempt<T, W, D, E, P>) -> &'static str {
    match attempt {
        Attempt::Finished(Ok(Completion::Committed(_))) => "committed",
        Attempt::Finished(Ok(Completion::Unknown { .. })) => "commit_readback",
        Attempt::Finished(Ok(Completion::Unchanged(_))) => "unchanged",
        Attempt::Finished(Err(_)) => "failed",
        Attempt::Retry(_) => "retry_write_conflict",
        Attempt::UnconfirmedAbort(_) => "abort_unconfirmed",
        Attempt::UnconfirmedCommit(_) => "commit_timeout_readback",
    }
}

// Rule — An attempt names the driver error of its body or of a commit without an answer. A commit that came too late names none.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures control_attempt_error_rule(*attempt, source)))]
pub fn attempt_error<T, W, D, E, P>(attempt: &Attempt<T, W, D, E, P>) -> Option<&E> {
    match attempt {
        Attempt::Finished(Ok(Completion::Unknown { error, .. })) => Some(error),
        Attempt::Finished(Ok(_)) => None,
        Attempt::Finished(Err(error)) => driver_error(error),
        Attempt::Retry(error) => driver_error(error),
        Attempt::UnconfirmedAbort(error) => driver_error(error),
        Attempt::UnconfirmedCommit(_) => None,
    }
}

// Rule — Only a confirmed write conflict runs again. Every other end returns to the caller with its own result.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures control_next_rule(attempt, next)))]
pub fn attempt_next<T, W, D, E, P>(attempt: Attempt<T, W, D, E, P>) -> Next<T, W, D, E, P> {
    match attempt {
        Attempt::Finished(result) => Next::Return(result),
        Attempt::Retry(error) => Next::Again(error),
        Attempt::UnconfirmedAbort(error) => Next::Return(Err(error)),
        Attempt::UnconfirmedCommit(completion) => Next::Return(Ok(completion)),
    }
}

// Rule — A control that ran out of attempts or time reports its last conflict, or a plain conflict when it never ran.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures control_last_error_rule(previous, late, error)))]
pub fn last_error<D, E>(previous: Option<BodyError<D, E>>, late: D) -> BodyError<D, E> {
    match previous {
        Some(error) => error,
        None => BodyError::Domain(late),
    }
}
