verus! {

pub open spec fn pause_verify_suspended_result<Runtime, Home, Delay, Wake>(
    observed: Result<(), PauseVerificationError>,
    runtime: Runtime,
    home: Home,
    retry_delay: Delay,
    result: Result<(Runtime, Home), PhaseBError<Delay, Wake>>,
) -> bool {
    match observed {
        Ok(()) => result == Ok((runtime, home)),
        Err(error) => {
            let stale = error is StaleFence;
            let retry = error is Unavailable || error is InputAuthorityUnavailable
                || error is NativeClaimNotReady || error is TransactionCleanupCapacityExhausted;
            &&& (stale ==> result == Err(PhaseBError::CustodyLost))
            &&& (retry ==> result == Err(PhaseBError::RetryAfter(retry_delay)))
            &&& (!stale && !retry ==> result == Err(PhaseBError::Fatal))
        },
    }
}

pub open spec fn pause_settle_funding_result<Error, Delay, Wake>(
    observed: Result<(), Error>,
    retry_delay: Delay,
    result: Result<(), PhaseBError<Delay, Wake>>,
) -> bool {
    &&& (observed is Ok ==> result == Ok(()))
    &&& (observed is Err ==> result == Err(PhaseBError::RetryAfter(retry_delay)))
}

}
