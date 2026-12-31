//! Bounded retirement of Agent receivers.

pub mod cooperative_handoff;

use crate::{
    receiver::{RETRIES_PER_PASS, receiver_custody_retry, receiver_retry_batch},
    receiver_maintenance::{
        ReceiverRetirementFacts, UnconfirmedRetirementCheck, admit_unconfirmed_retirement,
        inactive_retirement_observation,
    },
};
use cma_sandbox_domain::ownership::OwnershipError;
use cma_types::AgentId;
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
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

/// Observations and effects for recovering an unconfirmed retirement.
pub trait UnconfirmedRetirementPort: InactiveRetirementPort {
    fn owned_receivers(&self) -> impl Future<Output = Vec<Arc<Self::Authority>>> + Send;
    fn observe_retirement(
        &self,
        authority: &Self::Authority,
        check: UnconfirmedRetirementCheck,
    ) -> bool;
    fn forget_unconfirmed(
        &self,
        authority: &Arc<Self::Authority>,
    ) -> impl Future<Output = Result<bool, OwnershipError>> + Send;
    fn contain_unconfirmed_handoff(
        &self,
        authority: &Arc<Self::Authority>,
        error: Self::HandoffError,
    ) -> Result<(), OwnershipError>;
}

// formal: blocked — Observe the existing custody gates and execute receiver_retry_batch, receiver_custody_retry and inactive_handoff through the retirement port. | retirement::unconfirmed_retirement_keeps_custody_and_handoff_order
pub async fn recover_unconfirmed_retirements<Port: UnconfirmedRetirementPort>(
    port: &Port,
    cursor: &AtomicUsize,
) -> Result<(), OwnershipError> {
    let unconfirmed: Vec<_> = port
        .owned_receivers()
        .await
        .into_iter()
        .filter(|authority| {
            admit_unconfirmed_retirement(|check| port.observe_retirement(authority, check))
        })
        .collect();
    if unconfirmed.is_empty() {
        return Ok(());
    }

    let cursor = cursor.fetch_add(RETRIES_PER_PASS, Ordering::Relaxed);
    let plan = receiver_retry_batch(cursor, unconfirmed.len()).expect("unconfirmed is nonempty");
    for authority in unconfirmed.iter().cycle().skip(plan.start).take(plan.count) {
        if !receiver_custody_retry(port.forget_unconfirmed(authority).await)? {
            port.clear_timing(authority);
            continue;
        }
        port.detach_owner(authority);
        match inactive_handoff(port.handoff(authority).await) {
            InactiveHandoff::ClearTiming => port.clear_timing(authority),
            InactiveHandoff::KeepTiming => {}
            InactiveHandoff::Contain(error) => {
                port.contain_unconfirmed_handoff(authority, error)?
            }
        }
    }
    Ok(())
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
