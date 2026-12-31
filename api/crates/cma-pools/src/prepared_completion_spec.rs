verus! {

pub open spec fn prepared_retryable(
    original: PreparedCompletionState, failure: PreparedFailureKind,
) -> bool {
    &&& !(original is Ready || original is Claimed || original is Retiring || original is Retired)
    &&& !(failure is Other)
}

pub open spec fn prepared_completion_rule<T>(
    original: PreparedCompletionState,
    outcome: Result<(PreparedCompletionState, T), PreparedFailureKind>,
    result: PreparedCompletion<T>,
) -> bool {
    let retryable = outcome matches Err(failure) && prepared_retryable(original, failure);
    &&& (result is Publish <==> outcome.is_ok())
    &&& (result is Retry <==> retryable)
    &&& (result is Retire <==> outcome.is_err() && !retryable)
    &&& match result {
        PreparedCompletion::Publish { value, after_seconds } =>
            outcome matches Ok((state, published)) && published == value
                && after_seconds == if state is Ready { 5u64 } else { 0u64 },
        PreparedCompletion::Retry { after_seconds } => after_seconds == 5,
        PreparedCompletion::Retire { after_seconds } => after_seconds == 30,
    }
}

}
