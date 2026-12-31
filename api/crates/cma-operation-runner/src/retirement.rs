//! Bounded retirement of inactive Agent receivers.

use crate::{
    receiver::{receiver_retry_batch, RETRIES_PER_PASS},
    receiver_maintenance::{inactive_retirement_observation, ReceiverRetirementFacts},
};
use cma_sandbox_domain::ownership::OwnershipError;
use cma_types::AgentId;
use std::{
    future::Future,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_spec.rs");

/// Effects supplied by the Agent Store and the Manager's receiver registry.
pub trait InactiveRetirementPort: Sync {
    type Authority: Send + Sync;
    type AgentSnapshot: Send;
    type ReadError: Send;
    type HandoffError: Send;

    fn retain_timings(&self, owned: &[Arc<Self::Authority>]);
    fn agent_id<'a>(&self, authority: &'a Self::Authority) -> &'a AgentId;
    fn receiver_cancelled(&self, authority: &Self::Authority) -> bool;
    fn is_retiring(&self, authority: &Self::Authority) -> bool;
    fn read_agent<'a>(
        &'a self,
        id: &'a AgentId,
    ) -> impl Future<Output = Result<Option<Self::AgentSnapshot>, Self::ReadError>> + Send + 'a;
    fn retirement_facts(&self, agent: &Self::AgentSnapshot) -> ReceiverRetirementFacts<(), ()>;
    fn retirement_due(&self, authority: &Self::Authority, inactive: bool) -> bool;
    fn detach_owner(&self, authority: &Self::Authority);
    fn handoff(
        &self,
        authority: &Arc<Self::Authority>,
    ) -> impl Future<Output = Result<bool, Self::HandoffError>> + Send;
    fn contain_handoff_failure(
        &self,
        authority: &Arc<Self::Authority>,
        error: Self::HandoffError,
    ) -> Result<(), OwnershipError>;
    fn clear_timing(&self, authority: &Self::Authority);
}

/// Rule — Read an Agent only after observing a noncancelled receiver that is not retiring.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures inactive_retirement_may_read_result(retiring, read)))]
pub fn inactive_retirement_may_read(retiring: Option<bool>) -> bool {
    matches!(retiring, Some(false))
}

/// Follow-up for the exact receiver handoff result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InactiveHandoff<Error> {
    ClearTiming,
    KeepTiming,
    Contain(Error),
}

/// Rule — Clear timing after confirmed handoff. Keep timing on a pending handoff or pass the original error to containment.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures inactive_handoff_result(observed, plan)))]
pub fn inactive_handoff<Error>(observed: Result<bool, Error>) -> InactiveHandoff<Error> {
    match observed {
        Ok(true) => InactiveHandoff::ClearTiming,
        Ok(false) => InactiveHandoff::KeepTiming,
        Err(error) => InactiveHandoff::Contain(error),
    }
}

// formal: blocked — Prune timers and advance the existing cursor before applying receiver_retry_batch. Read the Store and carry out inactive_retirement_observation and inactive_handoff in order. | retirement::inactive_retirement_preserves_effect_order
pub async fn retire_inactive<Port: InactiveRetirementPort>(
    port: &Port,
    owned: &[Arc<Port::Authority>],
    cursor: &AtomicUsize,
) -> Result<(), OwnershipError> {
    port.retain_timings(owned);
    if owned.is_empty() {
        return Ok(());
    }
    let cursor = cursor.fetch_add(RETRIES_PER_PASS, Ordering::Relaxed);
    let plan = receiver_retry_batch(cursor, owned.len()).expect("owned is nonempty");
    for authority in owned.iter().cycle().skip(plan.start).take(plan.count) {
        // Cancelled receivers and unconfirmed retirements have separate recovery paths.
        let retiring = (!port.receiver_cancelled(authority)).then(|| port.is_retiring(authority));
        if !inactive_retirement_may_read(retiring) {
            continue;
        }
        let observed = tokio::time::timeout(
            Duration::from_secs(2),
            port.read_agent(port.agent_id(authority)),
        )
        .await;
        let evidence = match observed {
            Ok(Ok(agent)) => Ok(agent.as_ref().map(|agent| port.retirement_facts(agent))),
            _ => Err(()),
        };
        let Some(inactive) = inactive_retirement_observation(evidence) else {
            continue;
        };
        if !port.retirement_due(authority, inactive) {
            continue;
        }
        port.detach_owner(authority);
        match inactive_handoff(port.handoff(authority).await) {
            InactiveHandoff::ClearTiming => port.clear_timing(authority),
            InactiveHandoff::KeepTiming => {}
            InactiveHandoff::Contain(error) => port.contain_handoff_failure(authority, error)?,
        }
    }
    Ok(())
}
