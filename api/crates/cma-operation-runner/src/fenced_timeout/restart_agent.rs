use super::restart_agent_rules::{
    restart_activation, restart_provider_failure, restart_provider_reply, RestartActivationAction,
    RestartFailure, RestartProviderError, RestartProviderNext, RestartTimer, RestartUnpublished,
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

/// The outcome after releasing the original staged attachment.
#[derive(Debug, PartialEq, Eq)]
pub enum ReleasedRestart {
    StaleFence,
    Superseded,
    RollbackAtCutoff,
}

// formal: blocked — The registry rollback releases the staged attachment under its lock. restart_ready_action admits only an unpublished result here. wall_budget_open checks the actual SystemTime sample after the release. | fenced_timeout::restart_agent::restart_superseded_releases_before_sampling_the_cutoff
pub fn release_restart_ready<E>(
    pending: RestartUnpublished<E>,
    cutoff_ms: i64,
    release: impl FnOnce(),
    current_time_ms: impl FnOnce() -> Result<i64, E>,
) -> Result<ReleasedRestart, E> {
    release();
    match pending {
        RestartUnpublished::StaleFence => Ok(ReleasedRestart::StaleFence),
        RestartUnpublished::Superseded => {
            if wall_budget_open(current_time_ms()?, cutoff_ms) {
                Ok(ReleasedRestart::Superseded)
            } else {
                Ok(ReleasedRestart::RollbackAtCutoff)
            }
        }
        RestartUnpublished::Failed(error) => Err(error),
    }
}

// formal: blocked — Recovery and choice recording are asynchronous effects. restart_activation selects exactly one from the actual registry result. | fenced_timeout::restart_agent::restart_activation_runs_only_its_selected_followup
pub async fn follow_restart_activation<E, Recovery, Choices>(
    activated: Result<(), E>,
    recover: impl FnOnce() -> Recovery,
    record_choices: impl FnOnce() -> Choices,
) where
    Recovery: std::future::Future<Output = ()>,
    Choices: std::future::Future<Output = ()>,
{
    match restart_activation(activated) {
        RestartActivationAction::RecordChoices => record_choices().await,
        RestartActivationAction::Recover => recover().await,
    }
}
