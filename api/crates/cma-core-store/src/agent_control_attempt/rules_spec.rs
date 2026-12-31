verus! {

pub open spec fn control_stage_label_rule(stage: Stage, label: &str) -> bool {
    label@ == match stage {
        Stage::RestartDispatch => "restart_dispatch"@,
        Stage::RestartReady => "restart_ready"@,
        Stage::RestartRollbackReserve => "restart_rollback_reserve"@,
        Stage::RestartRollbackSettle => "restart_rollback_settle"@,
        Stage::Delete => "delete_settle"@,
        Stage::OwnerStop => "owner_stop_settle"@,
    }
}

pub open spec fn control_stage_limit_rule(stage: Stage, lease: i64, deadline: i64, limit: i64) -> bool {
    if stage == Stage::RestartDispatch || stage == Stage::RestartReady {
        limit == if lease < deadline { lease } else { deadline }
    } else {
        limit == lease
    }
}

pub open spec fn control_stage_time_rule(limit: i64, now: i64, longest: u64, time: u64) -> bool {
    let left = if limit - now > i64::MAX { i64::MAX as int } else { limit - now };
    if left <= 0 {
        time == 0
    } else {
        time == if left < longest { left } else { longest as int }
    }
}

pub open spec fn control_authority_rule(owned: bool, authority: Option<&str>, agent: &str, result: bool) -> bool {
    result == (owned ==> (authority matches Some(held) && held@ == agent@))
}

pub open spec fn control_driver_error_rule<D, E>(error: BodyError<D, E>, source: Option<&E>) -> bool {
    match error {
        BodyError::Domain(_) => source is None,
        BodyError::Driver(kept) => source matches Some(found) && *found == kept,
        BodyError::Fence(kept) => source matches Some(found) && *found == kept,
    }
}

#[verifier::prophetic]
pub open spec fn control_conflict_known<D, E, F: Fn(&E) -> bool>(error: BodyError<D, E>, conflict: F) -> bool {
    match error {
        BodyError::Domain(_) => true,
        BodyError::Driver(source) => conflict.requires((&source,)),
        BodyError::Fence(source) => conflict.requires((&source,)),
    }
}

#[verifier::prophetic]
pub open spec fn control_repeats_rule<D, E, F: Fn(&E) -> bool>(error: BodyError<D, E>, conflict: F, result: bool) -> bool {
    match error {
        BodyError::Domain(_) => !result,
        BodyError::Driver(source) => conflict.ensures((&source,), result),
        BodyError::Fence(source) => conflict.ensures((&source,), result),
    }
}

#[verifier::prophetic]
pub open spec fn control_reported_rule<D, E, F: Fn(E) -> D, G: Fn(E) -> D>(
    error: BodyError<D, E>, driver: F, fence: G, result: D,
) -> bool {
    match error {
        BodyError::Domain(refusal) => result == refusal,
        BodyError::Driver(source) => driver.ensures((source,), result),
        BodyError::Fence(source) => fence.ensures((source,), result),
    }
}

pub open spec fn control_failed_start_rule<T, W, D, E, P>(
    error: BodyError<D, E>, confirmed: bool, result: Attempt<T, W, D, E, P>,
) -> bool {
    match result {
        Attempt::Retry(kept) => confirmed && kept == error,
        Attempt::UnconfirmedAbort(kept) => !confirmed && kept == error,
        _ => false,
    }
}

pub open spec fn control_body_step_rule<T, W, D, E>(
    outcome: Option<Result<Body<T, W>, BodyError<D, E>>>, live: bool, late: D, step: BodyStep<T, W, D, E>,
) -> bool {
    match outcome {
        None => step == BodyStep::<T, W, D, E>::Abort(BodyError::Domain(late)),
        Some(Err(error)) => step == BodyStep::<T, W, D, E>::Abort(error),
        Some(Ok(Body::Unchanged(result))) => step == BodyStep::<T, W, D, E>::Leave(result),
        Some(Ok(Body::Write(write))) => step == if live {
            BodyStep::<T, W, D, E>::Commit(write)
        } else {
            BodyStep::<T, W, D, E>::Abort(BodyError::Domain(late))
        },
    }
}

pub open spec fn control_unchanged_rule<T, W, D, E, P>(
    result: T, ended: Option<Result<(), E>>, late: D, attempt: Attempt<T, W, D, E, P>,
) -> bool {
    match ended {
        Some(Ok(_)) => attempt == Attempt::<T, W, D, E, P>::Finished(Ok(Completion::Unchanged(result))),
        Some(Err(error)) => attempt == Attempt::<T, W, D, E, P>::UnconfirmedAbort(BodyError::Driver(error)),
        None => attempt == Attempt::<T, W, D, E, P>::UnconfirmedAbort(BodyError::Domain(late)),
    }
}

#[verifier::prophetic]
pub open spec fn control_aborted_rule<T, W, D, E, P, F: Fn(&E) -> bool>(
    error: BodyError<D, E>, conflict: F, confirmed: bool, attempt: Attempt<T, W, D, E, P>,
) -> bool {
    if confirmed {
        ||| control_repeats_rule(error, conflict, true) && attempt == Attempt::<T, W, D, E, P>::Retry(error)
        ||| control_repeats_rule(error, conflict, false) && attempt == Attempt::<T, W, D, E, P>::Finished(Err(error))
    } else {
        attempt == Attempt::<T, W, D, E, P>::UnconfirmedAbort(error)
    }
}

#[verifier::prophetic]
pub open spec fn control_committed_rule<T, W, D, E, P, F: Fn(&E) -> bool>(
    write: W, reply: CommitReply<E>, conflict: F, operation_time: Option<P>, attempt: Attempt<T, W, D, E, P>,
) -> bool {
    match reply {
        CommitReply::Committed => attempt == Attempt::<T, W, D, E, P>::Finished(Ok(Completion::Committed(write))),
        CommitReply::Unknown(error) => attempt == Attempt::<T, W, D, E, P>::Finished(Ok(Completion::Unknown { write, error, operation_time })),
        CommitReply::Late(error) => attempt == Attempt::<T, W, D, E, P>::UnconfirmedCommit(Completion::Unknown { write, error, operation_time }),
        CommitReply::Failed(error) => attempt == Attempt::<T, W, D, E, P>::Finished(Err(BodyError::Driver(error))),
        CommitReply::Retry(error) => {
            ||| conflict.ensures((&error,), true) && attempt == Attempt::<T, W, D, E, P>::Retry(BodyError::Driver(error))
            ||| conflict.ensures((&error,), false) && attempt == Attempt::<T, W, D, E, P>::Finished(Err(BodyError::Driver(error)))
        },
    }
}

pub open spec fn control_settled_rule<T, W, D, E, P>(attempt: Attempt<T, W, D, E, P>, result: bool) -> bool {
    result == !(attempt is UnconfirmedAbort || attempt is UnconfirmedCommit)
}

pub open spec fn control_attempt_label_rule<T, W, D, E, P>(attempt: Attempt<T, W, D, E, P>, label: &str) -> bool {
    label@ == match attempt {
        Attempt::Finished(Ok(Completion::Committed(_))) => "committed"@,
        Attempt::Finished(Ok(Completion::Unknown { .. })) => "commit_readback"@,
        Attempt::Finished(Ok(Completion::Unchanged(_))) => "unchanged"@,
        Attempt::Finished(Err(_)) => "failed"@,
        Attempt::Retry(_) => "retry_write_conflict"@,
        Attempt::UnconfirmedAbort(_) => "abort_unconfirmed"@,
        Attempt::UnconfirmedCommit(_) => "commit_timeout_readback"@,
    }
}

pub open spec fn control_attempt_error_rule<T, W, D, E, P>(attempt: Attempt<T, W, D, E, P>, source: Option<&E>) -> bool {
    match attempt {
        Attempt::Finished(Ok(Completion::Unknown { error, .. })) => source matches Some(found) && *found == error,
        Attempt::Finished(Ok(_)) => source is None,
        Attempt::Finished(Err(error)) => control_driver_error_rule(error, source),
        Attempt::Retry(error) => control_driver_error_rule(error, source),
        Attempt::UnconfirmedAbort(error) => control_driver_error_rule(error, source),
        Attempt::UnconfirmedCommit(_) => source is None,
    }
}

pub open spec fn control_next_rule<T, W, D, E, P>(attempt: Attempt<T, W, D, E, P>, next: Next<T, W, D, E, P>) -> bool {
    match next {
        Next::Again(error) => attempt == Attempt::<T, W, D, E, P>::Retry(error),
        Next::Return(Ok(completion)) => {
            ||| attempt == Attempt::<T, W, D, E, P>::Finished(Ok(completion))
            ||| attempt == Attempt::<T, W, D, E, P>::UnconfirmedCommit(completion)
        },
        Next::Return(Err(error)) => {
            ||| attempt == Attempt::<T, W, D, E, P>::Finished(Err(error))
            ||| attempt == Attempt::<T, W, D, E, P>::UnconfirmedAbort(error)
        },
    }
}

pub open spec fn control_last_error_rule<D, E>(previous: Option<BodyError<D, E>>, late: D, error: BodyError<D, E>) -> bool {
    match previous {
        Some(last) => error == last,
        None => error == BodyError::<D, E>::Domain(late),
    }
}

}
