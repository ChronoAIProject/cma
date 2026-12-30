verus! {

pub open spec fn restart_timer_result(remaining_ms: u64, open_timeout_ns: u128, timer: RestartTimer) -> bool {
    match timer {
        RestartTimer::ExecutionCutoff { remaining_ms: selected } =>
            selected == remaining_ms && selected as int * 1_000_000 <= open_timeout_ns as int,
        RestartTimer::OpenTimeout => (open_timeout_ns as int) < remaining_ms as int * 1_000_000,
    }
}

pub open spec fn restart_custody_result(
    loss: CustodyLoss,
    now_ms: i64,
    cutoff_ms: i64,
    action: RestartCustodyAction,
) -> bool {
    match action {
        RestartCustodyAction::Rollback => cutoff_ms <= now_ms,
        RestartCustodyAction::StaleFence => now_ms < cutoff_ms && loss is Withdrawn,
        RestartCustodyAction::Retry => now_ms < cutoff_ms && loss is Expired,
    }
}

pub open spec fn restart_provider_reply_result<T, E>(
    observed: Result<T, RestartProviderError<E>>,
    next: RestartProviderNext<T, E>,
) -> bool {
    match next {
        RestartProviderNext::Continue(reply) => observed == Ok(reply),
        RestartProviderNext::StaleFence => observed == Err(RestartProviderError::StaleFence),
        RestartProviderNext::Superseded => observed == Err(RestartProviderError::AccessRevoked),
        RestartProviderNext::Failure(error) => observed == Err(RestartProviderError::Other(error)),
    }
}

pub open spec fn restart_provider_failure_result<E, C>(
    error: E,
    cutoff_ms: i64,
    observed: Result<i64, C>,
    next: Result<RestartFailure<E>, C>,
) -> bool {
    match next {
        Err(clock_error) => observed == Err(clock_error),
        Ok(failure) => failure.error == error && match observed {
            Ok(now_ms) => failure.reached_cutoff == (cutoff_ms <= now_ms),
            Err(_) => false,
        },
    }
}

pub open spec fn restart_generation_result(recorded: Option<u64>, next: Option<u64>) -> bool {
    match next {
        Some(generation) => recorded is Some
            && recorded->Some_0 as int + 1 == generation as int,
        None => recorded is None || recorded == Some(u64::MAX),
    }
}

pub open spec fn restart_ready_action_result<E>(
    observed: Result<RestartReadyWrite, E>,
    next: RestartReadyAction<E>,
) -> bool {
    match next {
        RestartReadyAction::Activate => observed == Ok(RestartReadyWrite::Applied),
        RestartReadyAction::Release(RestartUnpublished::StaleFence) =>
            observed == Ok(RestartReadyWrite::StaleFence),
        RestartReadyAction::Release(RestartUnpublished::Superseded) =>
            observed == Ok(RestartReadyWrite::Superseded),
        RestartReadyAction::Release(RestartUnpublished::Failed(error)) => observed == Err(error),
    }
}

pub open spec fn restart_activation_result<E>(
    activated: Result<(), E>,
    action: RestartActivationAction,
) -> bool {
    (action is RecordChoices) == (activated is Ok)
}

pub open spec fn restart_runtime_matches_result(
    retained: RestartRuntime<'_>,
    observed: Option<RestartRuntime<'_>>,
    matches: bool,
) -> bool {
    matches <==> (observed is Some && (
        retained.sandbox@,
        retained.generation,
        retained.home@,
        retained.boot@,
    ) == (
        observed->Some_0.sandbox@,
        observed->Some_0.generation,
        observed->Some_0.home@,
        observed->Some_0.boot@,
    ))
}

}
