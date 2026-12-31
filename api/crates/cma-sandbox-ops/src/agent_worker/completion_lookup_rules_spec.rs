verus! {
pub open spec fn completion_lookup_rule<T, E>(delivery: Result<Result<T, E>, ()>, result: CompletionLookup<T>) -> bool {
    match result {
        CompletionLookup::Observed(admission) => delivery == Ok(Ok(admission)),
        CompletionLookup::StoreFailed => delivery is Ok && delivery->Ok_0 is Err,
        CompletionLookup::TimedOut => delivery is Err,
    }
}

pub open spec fn completion_timing_projection_rule(admission: Option<CompletionAdmission>, result: (Option<i64>, Option<bool>, Option<bool>)) -> bool {
    match admission {
        None => result == (None, None, None),
        Some(value) => result == (Some(value.admitted_at_ms), value.desktop, value.machine_included),
    }
}
}
