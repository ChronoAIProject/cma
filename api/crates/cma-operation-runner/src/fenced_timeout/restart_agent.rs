use super::restart_agent_rules::RestartTimer;
use super::restart_agent_rules::{
    restart_provider_failure, restart_provider_reply, RestartFailure, RestartProviderError,
    RestartProviderNext,
};
use super::wall_budget_open;

// formal: blocked — A SystemTime read supplies the actual clock. restart_timer selects whether a fresh observation is needed. wall_budget_open compares it with the original cutoff. | fenced_timeout::restart_agent::restart_timeout_reads_the_clock_only_for_the_open_timer
pub fn restart_timeout_reached<E>(
    timer: RestartTimer,
    cutoff_ms: i64,
    current_time_ms: impl FnOnce() -> Result<i64, E>,
) -> Result<bool, E> {
    match timer {
        RestartTimer::ExecutionCutoff { .. } => Ok(true),
        RestartTimer::OpenTimeout => Ok(!wall_budget_open(current_time_ms()?, cutoff_ms)),
    }
}

// formal: blocked — The caller's SystemTime read is a callback. restart_provider_reply restricts sampling to a retryable provider failure. restart_provider_failure checks the actual clock result and cutoff. | fenced_timeout::restart_agent::restart_provider_samples_clock_only_for_other_failures
pub fn restart_provider_result<T, E, C>(
    observed: Result<T, RestartProviderError<E>>,
    cutoff_ms: i64,
    current_time_ms: impl FnOnce() -> Result<i64, C>,
) -> Result<RestartProviderNext<T, RestartFailure<E>>, C> {
    match restart_provider_reply(observed) {
        RestartProviderNext::Continue(reply) => Ok(RestartProviderNext::Continue(reply)),
        RestartProviderNext::StaleFence => Ok(RestartProviderNext::StaleFence),
        RestartProviderNext::Superseded => Ok(RestartProviderNext::Superseded),
        RestartProviderNext::Failure(error) => {
            restart_provider_failure(error, cutoff_ms, current_time_ms())
                .map(RestartProviderNext::Failure)
        }
    }
}
