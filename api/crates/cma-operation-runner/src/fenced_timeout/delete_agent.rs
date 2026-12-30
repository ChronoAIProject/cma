use std::future::Future;

use super::delete_agent_rules::{delete_purge_action, DeletePurgeAction, DeletePurgeFailure};
use super::Outcome;

/// The original provider request and guarded writer for a numbered active Delete.
pub trait DeleteAgentPort: Sync {
    type Receipt: Send;
    type Retry: Send;
    type Error: Send;

    fn purge(
        &self,
    ) -> impl Future<Output = Result<Option<Self::Receipt>, DeletePurgeFailure<Self::Retry>>> + Send;

    fn settle(
        &self,
        receipt: Self::Receipt,
    ) -> impl Future<Output = Result<Outcome, Self::Error>> + Send;

    fn retry(
        &self,
        error: Self::Retry,
    ) -> impl Future<Output = Result<Outcome, Self::Error>> + Send;
}

// formal: blocked — The port uses Tokio's provider timeout and awaits the guarded Store transaction or retry. delete_purge_action selects the exact receipt or error before either write can run. | fenced_timeout::delete_agent::delete_settlement_waits_for_the_exact_purge_reply
pub async fn execute_agent_delete<P: DeleteAgentPort>(port: &P) -> Result<Outcome, P::Error> {
    match delete_purge_action(port.purge().await) {
        DeletePurgeAction::Settle(receipt) => port.settle(receipt).await,
        DeletePurgeAction::Retry(error) => port.retry(error).await,
        DeletePurgeAction::StaleFence => Ok(Outcome::StaleFence),
        DeletePurgeAction::Superseded => Ok(Outcome::Superseded),
        DeletePurgeAction::AwaitingQuiescence => Ok(Outcome::AwaitingQuiescence),
    }
}
