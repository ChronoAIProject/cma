//! Execute the order selected for a single fenced Stop dispatch.

use super::stop_agent_rules::{
    stop_action, stop_reply, stop_validation, StopAction, StopContinuation, StopDispatch,
};
use super::Outcome;
use std::future::Future;

pub trait StopAgentPort: Sync {
    type Lease: Send;
    type Reply: Send;
    type Failure: Send;
    type Receipt: Send;
    type Error: Send;

    fn dispatch(&self) -> impl Future<Output = StopDispatch<Self::Reply, Self::Failure>> + Send;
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
        failure: Self::Failure,
    ) -> impl Future<Output = Result<Outcome, Self::Error>> + Send;
}

// formal: blocked — Await the custody race and execute only the selected effect. | async | stop_reply, stop_action and stop_validation order the custody read, receipt validation, settlement and retry. | fenced_timeout::stop_agent::stop_receipt_requires_fresh_custody_and_validation
pub async fn execute_agent_stop<P: StopAgentPort>(port: &P) -> Result<Outcome, P::Error> {
    let continuation = match stop_reply(port.dispatch().await) {
        None => StopContinuation::AwaitingQuiescence,
        Some(reply) => match stop_action(port.confirm_lease(), reply) {
            StopAction::Validate { lease, reply } => {
                stop_validation(lease, port.validate_receipt(reply))
            }
            StopAction::Retry { lease, error } => return port.retry(lease, error).await,
            StopAction::RefuseCustody(error) => StopContinuation::Refuse(error),
            StopAction::StaleFence => return Ok(Outcome::StaleFence),
            StopAction::Superseded => return Ok(Outcome::Superseded),
            StopAction::AwaitingQuiescence => StopContinuation::AwaitingQuiescence,
        },
    };
    match continuation {
        StopContinuation::Settle { lease, receipt } => port.settle(lease, receipt).await,
        StopContinuation::Refuse(error) => Err(error),
        StopContinuation::AwaitingQuiescence => Ok(Outcome::AwaitingQuiescence),
    }
}
