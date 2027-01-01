verus! {

pub open spec fn allocation_deadline_rule<T>(
    output: Option<Result<T>>,
    outcome: AllocationDeadlineOutcome<T>,
) -> bool {
    &&& outcome.trace_timeout <==> output.is_none()
    &&& (output is Some ==> output == Some(outcome.result))
    &&& (output is None ==> outcome.result is Err && outcome.result->Err_0 is Unavailable)
}

}
