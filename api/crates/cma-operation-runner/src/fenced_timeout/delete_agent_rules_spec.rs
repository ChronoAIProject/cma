verus! {

pub open spec fn delete_purge_action_result<R, E>(
    reply: Result<Option<R>, DeletePurgeFailure<E>>,
    action: DeletePurgeAction<R, E>,
) -> bool {
    match action {
        DeletePurgeAction::Settle(receipt) => reply == Ok(Some(receipt)),
        DeletePurgeAction::AwaitingQuiescence => reply == Ok(None),
        DeletePurgeAction::StaleFence => reply == Err(DeletePurgeFailure::StaleFence),
        DeletePurgeAction::Superseded => reply == Err(DeletePurgeFailure::AccessRevoked),
        DeletePurgeAction::Retry(error) => reply == Err(DeletePurgeFailure::Retryable(error)),
    }
}

pub open spec fn control_retry_delay_result(
    is_hold: bool,
    is_stop: bool,
    configured_ns: u128,
    next: Option<u64>,
) -> bool {
    match next {
        Some(seconds) => (seconds == 30 && is_hold && configured_ns < 30_000_000_000)
            || (seconds == 1 && !is_hold && is_stop && configured_ns > 1_000_000_000),
        None => (is_hold ==> configured_ns >= 30_000_000_000)
            && (!is_hold && is_stop ==> configured_ns <= 1_000_000_000),
    }
}

pub open spec fn control_retry_write_delay_result<D>(
    base: D,
    policy: D,
    parked: bool,
    delay: D,
) -> bool {
    (parked ==> delay == policy) && (!parked ==> delay == base)
}

}
