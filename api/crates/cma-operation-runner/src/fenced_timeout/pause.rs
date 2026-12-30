//! Run retained Pause phase B under the common fenced timeout driver.

use std::future::Future;

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus},
};

use super::{
    pause_rules::{pause_action, pause_fences, PauseAction},
    OperationResource,
};

/// The exact claim and freshly read Sandbox coordinates for this attempt.
pub struct PauseObservation<'a> {
    pub resource: &'a OperationResource,
    pub claimed_id: &'a str,
    pub observed_id: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub status: SandboxStatus,
}

/// Effects of one retained Pause. The prepared value binds the same runtime
/// request, durable permit and roster to fencing, suspend and verification.
pub trait RetainedPausePort: Sync {
    type Prepared: Send + Sync;
    type Finality: Send;
    type Error: Send;

    fn observations(&self) -> PauseObservation<'_>;
    fn prepare(&self) -> impl Future<Output = Result<Self::Prepared, Self::Error>> + Send;
    fn refused(&self) -> Self::Error;
    fn roster(&self, prepared: &Self::Prepared) -> Vec<AgentStatus>;
    fn fence_receiver(&self, prepared: &Self::Prepared, index: usize);
    fn check_placement(&self, prepared: &Self::Prepared) -> Result<(), Self::Error>;
    fn suspend(
        &self,
        prepared: &Self::Prepared,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn verify_suspended(
        &self,
        prepared: &Self::Prepared,
    ) -> impl Future<Output = Result<Self::Finality, Self::Error>> + Send;
    fn settle_funding(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

// formal: blocked — Execute the Pause phase B plan through async store, registry, provider and funding ports. pause_action authorizes the attempt and pause_fences selects exactly the receiver fences. | fenced_timeout::retained_pause::pause_orders_permit_fences_suspend_and_verification
pub async fn suspend_retained<P: RetainedPausePort>(port: &P) -> Result<P::Finality, P::Error> {
    let observed = port.observations();
    if pause_action(
        observed.resource,
        observed.claimed_id,
        observed.observed_id,
        observed.kind,
        observed.phase,
        observed.status,
    ) != PauseAction::Suspend
    {
        return Err(port.refused());
    }

    let prepared = port.prepare().await?;
    for index in pause_fences(&port.roster(&prepared)) {
        port.fence_receiver(&prepared, index);
    }
    port.check_placement(&prepared)?;
    port.suspend(&prepared).await?;
    let finality = port.verify_suspended(&prepared).await?;
    port.settle_funding().await?;
    Ok(finality)
}
