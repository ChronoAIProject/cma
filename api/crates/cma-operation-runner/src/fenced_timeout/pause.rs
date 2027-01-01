//! Run retained Pause phase B under the common fenced timeout driver.

use std::future::Future;

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus},
};

use super::{
    pause_rules::{
        pause_action, pause_cancellation_after_fence, pause_cancellation_permit, pause_fences,
        PauseAction, PauseCancellationInspection, PauseCancellationPermit,
    },
    Confirmed, OperationResource,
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

// formal: core — Apply pause_action to the observed claim, fence the indices selected by pause_fences, then perform placement, suspend, verification and funding in that order. | fenced_timeout::pause_rules::pause_fences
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

// formal: core — Inspect only after the proved permit and provider fence decisions. | fenced_timeout::pause_rules::pause_cancellation_permit
pub async fn confirm_retained_cancellation<P, T, E, Fence, Inspect>(
    observed: Confirmed<Option<P>>,
    fence: impl FnOnce(P) -> Fence,
    inspect: impl FnOnce() -> Inspect,
) -> Result<Option<T>, E>
where
    Fence: Future<Output = Result<bool, E>>,
    Inspect: Future<Output = Result<Option<T>, E>>,
{
    match pause_cancellation_permit(observed) {
        PauseCancellationPermit::Refuse => return Ok(None),
        PauseCancellationPermit::NoDispatch => {}
        PauseCancellationPermit::Fence(permit) => {
            if let PauseCancellationInspection::Wait =
                pause_cancellation_after_fence(fence(permit).await)?
            {
                return Ok(None);
            }
        }
    }
    inspect().await
}
