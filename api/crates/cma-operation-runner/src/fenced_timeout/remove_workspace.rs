//! Execute a Workspace removal through its current custody and settlement ports.

use std::{future::Future, time::Duration};

use cma_runtime_wire::wire::v4::{RemoveWorkspaceRequest, RemoveWorkspaceResponse};
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::verus_verify;

use super::remove_workspace_rules::{
    removal_after_unavailable, removal_children_action, removal_initial_parent, removal_inspection,
    removal_offline_completion, removal_offline_eligible, removal_parent_action, removal_pre_pin,
    removal_reply, removal_samples_forward_budget, removal_send_action, RemovalAuthority,
    RemovalChildrenAction, RemovalParent, RemovalParentAction, RemovalParentRead, RemovalPrePin,
    RemovalPrePinAction, RemovalReply, RemovalReplyAction, RemovalSend, RemovalUnavailability,
};

/// A removal lease and its separately read original effect fence.
pub struct RemovalClaim {
    pub lease: ActiveOpLease,
    pub originating_fence: u64,
}

/// A receive result with the adapter error carried intact when it can be retried.
pub enum RemovalResponse<E> {
    Receipt(RemoveWorkspaceResponse),
    StaleFence,
    Unavailable(E),
}

/// Why the existing retry writer is needed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalRetry<Inspection, Receive> {
    AuthorityExpired,
    ParentChanged,
    OfflineChildrenPending,
    RuntimeUnavailable,
    WaitingForChildren,
    Inspection(Inspection),
    OwnerUnconfirmed,
    FinalityPending,
    Unavailable(Receive),
}

/// Reads and effects of a removal attempt. The caller retains all durable
/// guards and reconciliation at their storage boundary.
pub trait RemoveWorkspacePort: Sync {
    type Parent: Send + Sync;
    type Children: Send + Sync;
    type Runtime: Send + Sync;
    type Owner: Send;
    type InspectionError: Send;
    type ReceiveError: Send;
    type Error: Send;

    fn workspace_owner(&self) -> &str;
    fn read_parent(&self)
        -> impl Future<Output = Result<Option<Self::Parent>, Self::Error>> + Send;
    fn parent_fields<'a>(&self, parent: &'a Self::Parent) -> RemovalParent<'a>;
    fn parent_authority(&self, parent: &Self::Parent) -> RemovalAuthority;
    fn settle_offline(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn read_claim(&self) -> impl Future<Output = Result<RemovalClaim, Self::Error>> + Send;
    fn sample_budget(&self, claim: &RemovalClaim) -> Option<Duration>;
    fn advance_children(
        &self,
        parent: &Self::Parent,
        claim: &RemovalClaim,
    ) -> impl Future<Output = Result<Option<Self::Children>, Self::Error>> + Send;
    fn inspect(&self) -> impl Future<Output = Result<Self::Runtime, Self::InspectionError>> + Send;
    fn request(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
        children: &Self::Children,
    ) -> Result<RemoveWorkspaceRequest, Self::Error>;
    fn confirm_owner(
        &self,
        runtime: &Self::Runtime,
    ) -> impl Future<Output = Option<Self::Owner>> + Send;
    fn pin_target(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
        children: &Self::Children,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn check_work_authority(&self) -> Result<(), Self::Error>;
    fn send(
        &self,
        owner: Self::Owner,
        runtime: &Self::Runtime,
        request: &RemoveWorkspaceRequest,
        budget: Duration,
    ) -> impl Future<Output = RemovalResponse<Self::ReceiveError>> + Send;
    fn fence_expired(
        &self,
        claim: &RemovalClaim,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn reschedule_pending(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn retry(
        &self,
        reason: RemovalRetry<Self::InspectionError, Self::ReceiveError>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn publish(
        &self,
        runtime: &Self::Runtime,
        claim: &RemovalClaim,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn finished(&self);
    fn missing_parent(&self) -> Self::Error;
    fn conflict(&self) -> Self::Error;
}

// formal: blocked — The async port executes the ordered removal plan using the observed parent, custody, child witness, both budget samples and typed receipt. | remove_workspace_boundary::recording::dispatch_waits_for_pin_and_publishes_only_the_exact_reply
pub async fn run_remove_workspace<P: RemoveWorkspacePort>(port: &P) -> Result<(), P::Error> {
    let parent = match removal_initial_parent(port.read_parent().await) {
        RemovalParentRead::Present(parent) => parent,
        RemovalParentRead::Missing => return Err(port.missing_parent()),
        RemovalParentRead::Unavailable(error) => return Err(error),
    };
    if removal_offline_completion(settle_offline(port, Some(&parent)).await?) {
        return Ok(());
    }
    let parent_fields = port.parent_fields(&parent);
    let retry = match removal_parent_action(
        port.parent_authority(&parent),
        parent_fields,
        port.workspace_owner(),
    ) {
        RemovalParentAction::AuthorityExpired => Some(RemovalRetry::AuthorityExpired),
        RemovalParentAction::ParentChanged => Some(RemovalRetry::ParentChanged),
        RemovalParentAction::OfflineChildrenPending => Some(RemovalRetry::OfflineChildrenPending),
        RemovalParentAction::RuntimeUnavailable => Some(RemovalRetry::RuntimeUnavailable),
        RemovalParentAction::Conflict => return Err(port.conflict()),
        RemovalParentAction::ReadOperation => None,
    };
    if let Some(retry) = retry {
        return port.retry(retry).await;
    }

    let claim = port.read_claim().await?;
    let phase = claim.lease.phase;
    let sample_forward_budget = removal_samples_forward_budget(phase);
    let budget = sample_forward_budget
        .then(|| port.sample_budget(&claim))
        .flatten();
    let children = match removal_children_action(phase, budget, parent_fields.status) {
        RemovalChildrenAction::Fence => return fence_expired(port, &claim).await,
        RemovalChildrenAction::Advance => match removal_pre_pin(RemovalPrePin::Children(
            port.advance_children(&parent, &claim).await?,
        )) {
            RemovalPrePinAction::Proceed(children) => children,
            RemovalPrePinAction::RescheduleChildren => return port.reschedule_pending().await,
            RemovalPrePinAction::RetryOwner => {
                return port.retry(RemovalRetry::OwnerUnconfirmed).await
            }
        },
        RemovalChildrenAction::Wait => return port.retry(RemovalRetry::WaitingForChildren).await,
    };
    let runtime = match removal_inspection(port.inspect().await) {
        Ok(runtime) => runtime,
        Err(retry) => return port.retry(retry).await,
    };
    let request = port.request(&runtime, &claim, &children)?;
    let owner = match removal_pre_pin(RemovalPrePin::Owner(port.confirm_owner(&runtime).await)) {
        RemovalPrePinAction::Proceed(owner) => owner,
        RemovalPrePinAction::RescheduleChildren => return port.reschedule_pending().await,
        RemovalPrePinAction::RetryOwner => return port.retry(RemovalRetry::OwnerUnconfirmed).await,
    };
    port.pin_target(&runtime, &claim, &children).await?;
    port.check_work_authority()?;
    let budget = sample_forward_budget
        .then(|| port.sample_budget(&claim))
        .flatten();
    let budget = match removal_send_action(phase, budget) {
        RemovalSend::Fence => return fence_expired(port, &claim).await,
        RemovalSend::Forward(budget) => budget,
        RemovalSend::Probe(seconds) => Duration::from_secs(seconds),
    };
    let response = port.send(owner, &runtime, &request, budget).await;
    let request_identity = request.request_identity();
    let action = match response {
        RemovalResponse::Receipt(reply) => removal_reply(
            request_identity,
            RemovalReply::Receipt(reply.reply_evidence()),
        ),
        RemovalResponse::StaleFence => removal_reply(request_identity, RemovalReply::StaleFence),
        RemovalResponse::Unavailable(error) => {
            removal_reply(request_identity, RemovalReply::Unavailable(error))
        }
    };
    match action {
        RemovalReplyAction::Conflict => Err(port.conflict()),
        RemovalReplyAction::TryOffline(error) => {
            let parent = port.read_parent().await?;
            match removal_after_unavailable(settle_offline(port, parent.as_ref()).await?, error) {
                RemovalUnavailability::Settled => Ok(()),
                RemovalUnavailability::Retry(error) => {
                    port.retry(RemovalRetry::Unavailable(error)).await
                }
            }
        }
        RemovalReplyAction::Publish => {
            port.publish(&runtime, &claim).await?;
            port.finished();
            Ok(())
        }
    }
}

// formal: blocked — The async port tries offline settlement only for the eligible parent and emits success only after a terminal store answer. | remove_workspace_boundary::recording::unavailable_reply_rechecks_offline_and_stale_reply_does_not
async fn settle_offline<P: RemoveWorkspacePort>(
    port: &P,
    parent: Option<&P::Parent>,
) -> Result<Option<bool>, P::Error> {
    let observed = parent.map(|parent| port.parent_fields(parent));
    if !removal_offline_eligible(observed, port.workspace_owner()) {
        return Ok(None);
    }
    let settled = Some(port.settle_offline().await?);
    if removal_offline_completion(settled) {
        port.finished();
    }
    Ok(settled)
}

// formal: blocked — The async port fences under the numbered lease before retrying; a failed fence returns before a retry. | remove_workspace_boundary::recording::expired_forward_budget_fences_before_retry_and_sends_nothing
async fn fence_expired<P: RemoveWorkspacePort>(
    port: &P,
    claim: &RemovalClaim,
) -> Result<(), P::Error> {
    port.fence_expired(claim).await?;
    port.retry(RemovalRetry::FinalityPending).await
}
