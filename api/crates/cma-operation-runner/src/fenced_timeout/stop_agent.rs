use std::future::Future;

use super::stop_agent_rules::{stop_action, stop_reply, StopAction, StopDispatch};
use super::Outcome;

/// Effects over one existing Stop request, with its fixed runtime and Agent slot.
pub trait StopAgentPort: Sync {
    type Lease: Send;
    type Reply: Send;
    type Retry: Send;
    type Receipt: Send;
    type Error: Send;

    fn dispatch(&self) -> impl Future<Output = StopDispatch<Self::Reply, Self::Retry>> + Send;

    fn confirm_lease(&self) -> Result<Self::Lease, Self::Error>;

    fn validate_receipt(&self, reply: Self::Reply) -> Result<Self::Receipt, Self::Error>;

    fn settle(
        &self,
        lease: Self::Lease,
        receipt: Self::Receipt,
    ) -> impl Future<Output = Result<Outcome, Self::Error>> + Send;

    fn retry(
        &self,
        lease: Self::Lease,
        error: Self::Retry,
    ) -> impl Future<Output = Result<Outcome, Self::Error>> + Send;
}

// formal: blocked — The port awaits Tokio's biased custody/provider select and the guarded Store calls. stop_reply requires a completed dispatch before the custody reread. stop_action checks that reread before routing the exact receipt or failure. | fenced_timeout::stop_agent::stop_receipt_requires_fresh_custody_and_validation
pub async fn execute_agent_stop<P: StopAgentPort>(port: &P) -> Result<Outcome, P::Error> {
    let Some(reply) = stop_reply(port.dispatch().await) else {
        return Ok(Outcome::AwaitingQuiescence);
    };
    match stop_action(port.confirm_lease(), reply) {
        StopAction::Settle { lease, reply } => {
            let receipt = port.validate_receipt(reply)?;
            port.settle(lease, receipt).await
        }
        StopAction::Retry { lease, error } => port.retry(lease, error).await,
        StopAction::RefuseCustody(error) => Err(error),
        StopAction::StaleFence => Ok(Outcome::StaleFence),
        StopAction::Superseded => Ok(Outcome::Superseded),
        StopAction::AwaitingQuiescence => Ok(Outcome::AwaitingQuiescence),
    }
}
