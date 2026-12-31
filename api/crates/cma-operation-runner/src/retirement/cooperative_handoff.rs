//! Preserve the Manager's cooperative receiver handoff order.

use super::{InactiveHandoff, InactiveRetirementPort, inactive_handoff};
use cma_sandbox_domain::ownership::OwnershipError;
use std::{future::Future, sync::Arc, time::Duration};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cooperative_handoff_spec.rs");

/// Effects of a cooperative retirement through the current Manager.
pub trait CooperativeHandoffPort: InactiveRetirementPort {
    fn cancelled_receivers(&self) -> impl Future<Output = Vec<Arc<Self::Authority>>> + Send;
    fn owner_is_current(&self, authority: &Self::Authority) -> bool;
    fn cooperative_retirement_eligible(
        &self,
        authority: &Self::Authority,
        agent: Option<&Self::AgentSnapshot>,
    ) -> bool;
    fn release_displaced_lease(
        &self,
        authority: &Self::Authority,
        agent: Option<&Self::AgentSnapshot>,
    ) -> impl Future<Output = ()> + Send;
    fn contain_cooperative_handoff(
        &self,
        authority: &Arc<Self::Authority>,
        error: Self::HandoffError,
    ) -> Result<(), OwnershipError>;
    fn handoff_ownership_error(&self, error: Self::HandoffError) -> OwnershipError;
}

/// The observation taken at the current step of cooperative handoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CooperativeAuthority {
    Cancelled(bool),
    Current(bool),
}

/// The first action authorized by the receiver observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CooperativeHandoffStep {
    DetachCancelled,
    ObserveCurrent,
    ReadAgent,
    Skip,
}

/// Rule — A cancelled receiver can be detached. Only a noncancelled receiver
/// samples current custody, and only current custody can read the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures cooperative_handoff_step_result(observed, step)))]
pub fn cooperative_handoff_step(observed: CooperativeAuthority) -> CooperativeHandoffStep {
    match observed {
        CooperativeAuthority::Cancelled(true) => CooperativeHandoffStep::DetachCancelled,
        CooperativeAuthority::Cancelled(false) => CooperativeHandoffStep::ObserveCurrent,
        CooperativeAuthority::Current(true) => CooperativeHandoffStep::ReadAgent,
        CooperativeAuthority::Current(false) => CooperativeHandoffStep::Skip,
    }
}

/// Rule — A successful timed Store read forwards the exact Agent observation,
/// including confirmed absence. Failed reads and timeouts supply no observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooperative_handoff_snapshot_result(observed, result)))]
pub fn cooperative_handoff_snapshot<Agent, ReadError, Timeout>(
    observed: Result<Result<Option<Agent>, ReadError>, Timeout>,
) -> Option<Option<Agent>> {
    match observed {
        Ok(Ok(agent)) => Some(agent),
        Ok(Err(_)) | Err(_) => None,
    }
}

// formal: blocked — Await current Manager custody and the bounded Agent read through the port. Follow cooperative_handoff_step, cooperative_handoff_snapshot and inactive_handoff. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
pub async fn maintain_handoffs<Port: CooperativeHandoffPort>(
    port: &Port,
    candidates: Vec<Arc<Port::Authority>>,
) -> Result<(), OwnershipError> {
    let cancelled = port.cancelled_receivers().await;
    for authority in cancelled.into_iter().chain(candidates) {
        let first = cooperative_handoff_step(CooperativeAuthority::Cancelled(
            port.receiver_cancelled(&authority),
        ));
        if first == CooperativeHandoffStep::DetachCancelled {
            port.detach_owner(&authority);
            match inactive_handoff(port.handoff(&authority).await) {
                InactiveHandoff::ClearTiming => port.clear_timing(&authority),
                InactiveHandoff::KeepTiming => {}
                InactiveHandoff::Contain(error) => return Err(port.handoff_ownership_error(error)),
            }
            continue;
        }
        let current = cooperative_handoff_step(CooperativeAuthority::Current(
            port.owner_is_current(&authority),
        ));
        if current != CooperativeHandoffStep::ReadAgent {
            continue;
        }
        let observed = tokio::time::timeout(
            Duration::from_secs(2),
            port.read_agent(port.agent_id(&authority)),
        )
        .await;
        let Some(agent) = cooperative_handoff_snapshot(observed) else {
            continue;
        };
        if !port.cooperative_retirement_eligible(&authority, agent.as_ref()) {
            continue;
        }
        port.release_displaced_lease(&authority, agent.as_ref())
            .await;
        port.detach_owner(&authority);
        match inactive_handoff(port.handoff(&authority).await) {
            InactiveHandoff::ClearTiming => port.clear_timing(&authority),
            InactiveHandoff::KeepTiming => {}
            InactiveHandoff::Contain(error) => {
                port.contain_cooperative_handoff(&authority, error)?
            }
        }
    }
    Ok(())
}
