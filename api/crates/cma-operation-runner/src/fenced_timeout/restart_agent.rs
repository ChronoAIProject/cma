//! Execute the selected publication effects for a staged Restart attachment.

use super::restart_agent_rules::{
    restart_followup, restart_publication, RestartFollowup, RestartPublication, RestartReady,
};
use super::wall_budget_open;
use std::future::Future;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartCompletion {
    Published,
    Superseded,
    StaleFence,
    RollbackAtCutoff,
}

// formal: blocked — Release the staged connection before reading the wall clock on supersession. | async | restart_publication selects the follow-up and wall_budget_open compares the sampled cutoff. | fenced_timeout::restart_agent::restart_ready_releases_before_sampling
pub async fn finish_restart<E, Activation, Recovery, Choices>(
    write: RestartReady<E>,
    cutoff_ms: i64,
    release: impl FnOnce(),
    clock: impl FnOnce() -> Result<i64, E>,
    activate: impl FnOnce() -> Result<(), Activation>,
    recover: impl FnOnce() -> Recovery,
    record: impl FnOnce() -> Choices,
) -> Result<RestartCompletion, E>
where
    Recovery: Future<Output = ()>,
    Choices: Future<Output = ()>,
{
    match restart_publication(write) {
        RestartPublication::Activate => {
            match restart_followup(activate()) {
                RestartFollowup::RecordChoices => record().await,
                RestartFollowup::RecoverAttachment => recover().await,
            }
            Ok(RestartCompletion::Published)
        }
        RestartPublication::ReleaseStale => {
            release();
            Ok(RestartCompletion::StaleFence)
        }
        RestartPublication::ReleaseFailed(error) => {
            release();
            Err(error)
        }
        RestartPublication::ReleaseAndSample => {
            release();
            if wall_budget_open(clock()?, cutoff_ms) {
                Ok(RestartCompletion::Superseded)
            } else {
                Ok(RestartCompletion::RollbackAtCutoff)
            }
        }
    }
}
