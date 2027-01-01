//! Race the original deadline timer, receiver custody and numbered Restart effect.

use std::future::Future;

use cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss;
use layer3_adapter::AdapterError;

pub enum RestartAttempt<T> {
    TimerElapsed,
    CustodyLost(CustodyLoss),
    Provider(Result<T, AdapterError>),
}

// formal: blocked — Use Tokio biased select to observe deadline, custody and provider completion in that order. | restart_attempt::restart_observes_timer_custody_and_provider_in_order
pub async fn select_restart_attempt<T>(
    timer: impl Future<Output = ()>,
    custody_loss: impl Future<Output = CustodyLoss>,
    provider: impl Future<Output = Result<T, AdapterError>>,
) -> RestartAttempt<T> {
    tokio::select! {
        biased;
        () = timer => RestartAttempt::TimerElapsed,
        loss = custody_loss => RestartAttempt::CustodyLost(loss),
        result = provider => RestartAttempt::Provider(result),
    }
}
