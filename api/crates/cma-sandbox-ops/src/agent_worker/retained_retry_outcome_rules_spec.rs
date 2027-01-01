verus! {

pub open spec fn retained_retry_outcome_rule<E>(
    failure: RetainedRetryFailure<E>, outcome: RetainedRetryOutcome<E>,
) -> bool {
    &&& (outcome is Skip <==> failure is StoreConflict)
    &&& (outcome is RecordRuntimeUnavailable <==> match failure {
        RetainedRetryFailure::AttachmentRetry { current, .. } => current,
        _ => false,
    })
    &&& match outcome {
        RetainedRetryOutcome::Propagate(error) => match failure {
            RetainedRetryFailure::Other(original) => error == original,
            RetainedRetryFailure::AttachmentRetry { current: false, error: original } => error == original,
            _ => false,
        },
        _ => true,
    }
}

}
