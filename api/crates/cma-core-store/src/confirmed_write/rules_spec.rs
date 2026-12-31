verus! {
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
