verus! {
pub open spec fn attempted_round_rule<T, W, E>(attempted: Result<Attempted<T, W>, E>, step: RoundStep<T, W, E>) -> bool {
    match attempted {
        Ok(Attempted::Kept(answer)) => step == RoundStep::<T, W, E>::Keep(answer),
        Ok(Attempted::Written { answer, record }) => step == RoundStep::<T, W, E>::Commit { answer, record },
        Err(error) => step == RoundStep::<T, W, E>::Unsent(error),
    }
}

pub open spec fn lost_commit_readback_rule<T, E>(time: Option<T>, error: E, plan: Readback<T, E>) -> bool {
    match time {
        Some(at) => plan == Readback::<T, E>::At { time: at, error },
        None => plan == Readback::<T, E>::Untimed(error),
    }
}

pub open spec fn failure_end<R, E>(transient: bool, error: E) -> UnsentEnd<R, E> {
    if transient { UnsentEnd::Again(error) } else { UnsentEnd::Unavailable(error) }
}

pub open spec fn unsent_write_step_rule<R, E>(unsent: UnsentWrite<R, E>, step: UnsentStep<R, E>) -> bool {
    match unsent {
        UnsentWrite::NotStarted { transient, error } => !step.abort && step.end == failure_end::<R, E>(transient, error),
        UnsentWrite::Driver { transient, error } => step.abort && step.end == failure_end::<R, E>(transient, error),
        UnsentWrite::Refused(refusal) => step.abort && step.end == UnsentEnd::<R, E>::Refused(refusal),
    }
}
}
