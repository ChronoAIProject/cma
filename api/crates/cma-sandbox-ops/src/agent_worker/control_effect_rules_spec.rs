verus! {

pub open spec fn timed_stop_reply_rule<R, E>(
    observed: Option<Result<R, RestartProviderError<E>>>,
    reply: StopReply<R, E>,
) -> bool {
    match reply {
        StopReply::Accepted(receipt) => observed == Some(Ok(receipt)),
        StopReply::StaleFence => observed == Some(Err(RestartProviderError::StaleFence)),
        StopReply::AccessRevoked => observed == Some(Err(RestartProviderError::AccessRevoked)),
        StopReply::Failed(error) => observed == Some(Err(RestartProviderError::Other(error))),
        StopReply::TimedOut => observed.is_none(),
    }
}

pub open spec fn timed_delete_reply_rule<R, E>(
    observed: Option<Result<R, RestartProviderError<E>>>,
    reply: Result<Option<R>, DeletePurgeFailure<E>>,
) -> bool {
    match reply {
        Ok(Some(receipt)) => observed == Some(Ok(receipt)),
        Ok(None) => observed.is_none(),
        Err(DeletePurgeFailure::StaleFence) => observed == Some(Err(RestartProviderError::StaleFence)),
        Err(DeletePurgeFailure::AccessRevoked) => observed == Some(Err(RestartProviderError::AccessRevoked)),
        Err(DeletePurgeFailure::Retryable(error)) =>
            observed == Some(Err(RestartProviderError::Other(error))),
    }
}

}
