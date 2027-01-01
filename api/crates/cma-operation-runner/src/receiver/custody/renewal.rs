//! Same-epoch renewal of the confirmed Sandbox receiver while one Workspace
//! mutation runs longer than the receiver lease.
//!
//! The Mongo grant and the runtime's acknowledgement commit separately. Each
//! renewal therefore proves the exact pinned grant before it refreshes the
//! receiver (the preproof: a same-epoch extension of a still-live grant) and
//! again after the receiver acknowledges (the postproof: a fresh read of that
//! same grant). The manager extends its local deadline only when both succeed
//! before the previous deadline passes.
//!
//! Renewal revokes nothing remotely. If the grant is lost between the preproof
//! and the acknowledgement, the in-flight confirmation can still refresh the
//! runtime's lease for the old owner. Safety rests on three things: the
//! mandatory postproof, the previous deadline refusing local authority, and
//! the runtime serializing any higher-epoch owner behind effects the old owner
//! already started.

use std::{fmt::Display, future::Future};

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_domain::{lease::ActiveOpLease, placement::WorkScope, status::SandboxStatus};
use cma_types::{sandbox_shard_id, SandboxId};
use tokio::time::Instant;

use super::{
    scope_contains, undispatched_create, ActiveReceiverPurpose, CustodyRequest, CONFIRMATION_BUDGET,
};
use crate::{
    fenced_timeout::OperationContext,
    receiver::{
        confirmation::{
            confirm_receiver, owner_token, refresh_receiver, ReceiverConfirmationPort,
            ReceiverGrant,
        },
        provisioning_create, provisioning_readback, receiver_owner_echo_matches,
        receiver_send_action,
        renewing_send::ConfirmedSandboxReceiver,
        targets::{ReceiverTarget, ReceiverTargetParent},
        workspace_receiver_route, ReceiverSendAction, ReceiverSendObservation,
        WorkspaceReceiverRoute,
    },
    routing::renewal_scope_matches,
    shard_router::DispatchRouting,
};

/// The exact grant a receiver was confirmed under. Renewal proves this same
/// parent snapshot, member, epoch, runtime, handle and fence again, under the
/// same placement revision.
struct ReceiverPin<Parent> {
    /// The identity of `parent`.
    sandbox: SandboxId,
    parent: Parent,
    custody: PinnedCustody,
    target: ReceiverTarget,
    write_fence: u64,
    placement_revision: u64,
}

enum PinnedCustody {
    /// The Active Sandbox's independent receiver grant.
    Active(ActiveReceiverPurpose),
    /// The executing Create operation that bootstraps a Provisioning Sandbox.
    /// Its own worker renews the operation lease; renewal proves it again.
    Operation(Box<OperationContext>),
}

/// A Workspace receiver with the pin its renewal proves again. Only
/// [`confirm_renewable_workspace`] builds one, from the grant it confirmed:
/// an effect may start before the first renewal, so no other pairing of a
/// receiver and a pin may exist.
pub struct RenewableReceiver<Parent> {
    receiver: ConfirmedSandboxReceiver,
    pin: ReceiverPin<Parent>,
}

/// The installed custody that renews a receiver it confirmed.
#[async_trait::async_trait]
pub trait ReceiverRenewal<Parent>: Send + Sync {
    type Error: Display;

    /// Renew `receiver` at its pinned epoch before `previous`, the deadline
    /// already acknowledged, and return its new deadline. `None` when the
    /// pinned grant was not proved both before and after the confirmation.
    async fn renew_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableReceiver<Parent>,
        previous: Instant,
    ) -> Result<Option<Instant>, Self::Error>;
}

impl<Parent> RenewableReceiver<Parent> {
    /// The receiver that was confirmed, with its acknowledged owner and lease.
    // formal: no decision — Borrow the confirmed receiver.
    pub fn receiver(&self) -> &ConfirmedSandboxReceiver {
        &self.receiver
    }

    /// Whether `scope` is still the placement this receiver was confirmed
    /// under: the same member, owning the Sandbox's bucket, at the same
    /// placement revision. A bucket lost and regained carries a newer
    /// revision, even when a membership watch coalesces the loss and regain.
    // formal: core — Resolve the pinned Sandbox shard and test the member and placement revision. | routing::renewal_scope_matches
    fn placed(&self, scope: &WorkScope<'_>) -> bool {
        renewal_scope_matches(
            scope,
            &self.pin.target.member,
            self.pin.placement_revision,
            sandbox_shard_id(self.pin.sandbox.as_str()),
        )
    }

    /// Send `effect`, renewing through `custody` while the current placement
    /// is the one this receiver was confirmed under. Each renewal checks the
    /// placement before it starts and again after its postproof; another
    /// placement, like a lost grant, ends the attempt at once.
    // formal: core — Renew the pinned receiver of the exact handle through the renewing send. | receiver::receiver_send_action
    pub async fn send_placed<Custody, F>(
        &self,
        custody: &Custody,
        routing: &DispatchRouting,
        handle: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output>
    where
        Custody: ReceiverRenewal<Parent> + ?Sized,
        F: Future,
    {
        self.receiver
            .send_renewing(handle, effect, |previous| {
                self.renew_placed(custody, routing, previous)
            })
            .await
    }

    // formal: core — Return the renewed deadline, or trace why the renewal ended. | routing::renewal_scope_matches
    async fn renew_placed<Custody>(
        &self,
        custody: &Custody,
        routing: &DispatchRouting,
        previous: Instant,
    ) -> Option<Instant>
    where
        Custody: ReceiverRenewal<Parent> + ?Sized,
    {
        let (reason, error) = match self.placed_renewal(custody, routing, previous).await {
            Ok(until) => return Some(until),
            Err(ended) => ended,
        };
        let owner = &self.receiver.acknowledgement.owner;
        tracing::warn!(
            sandbox_id = %owner.runtime.sandbox_id,
            owner_epoch = owner.epoch,
            reason,
            error = error.as_ref().map(tracing::field::display),
            "Workspace Sandbox receiver renewal ended the mutation attempt"
        );
        None
    }

    /// The renewed deadline, or why there is none and the error of custody.
    // formal: core — Check the pinned placement before the renewal starts and again after its postproof. | routing::renewal_scope_matches
    async fn placed_renewal<Custody>(
        &self,
        custody: &Custody,
        routing: &DispatchRouting,
        previous: Instant,
    ) -> Result<Instant, (&'static str, Option<Custody::Error>)>
    where
        Custody: ReceiverRenewal<Parent> + ?Sized,
    {
        let renewed = {
            let view = routing.snapshot(Instant::now());
            let Some(scope) = view.as_ref().and_then(|view| view.work_scope()) else {
                return Err(("its placement is unavailable", None));
            };
            if !self.placed(&scope) {
                return Err(("its placement changed", None));
            }
            custody.renew_receiver(&scope, self, previous).await
        };
        match renewed {
            Ok(Some(until)) if self.still_placed(routing) => Ok(until),
            Ok(Some(_)) => Err(("its placement changed", None)),
            Ok(None) => Err(("the grant was not proved again", None)),
            Err(error) => Err(("custody was unavailable", Some(error))),
        }
    }

    // formal: core — Read a fresh view and test the pinned placement on it. | routing::renewal_scope_matches
    fn still_placed(&self, routing: &DispatchRouting) -> bool {
        let Some(view) = routing.snapshot(Instant::now()) else {
            return false;
        };
        let Some(scope) = view.work_scope() else {
            return false;
        };
        self.placed(&scope)
    }
}

/// Confirm the receiver for one Workspace mutation and pin its grant:
/// an Active Sandbox's independent receiver, or the receiver of the
/// executing Create operation that bootstraps a Provisioning Sandbox.
/// `observe` views the parent. The three reads are the Store's: its committed
/// receiver epoch, zero before one was established, its admitted operation,
/// and the proof that a Create was not dispatched.
// formal: core — Read the exact status, then use its checked route before reading the existing receiver grant. | receiver::workspace_receiver_route
pub async fn confirm_renewable_workspace<
    'a,
    Port,
    Parent,
    Failure,
    Observed,
    Epoch,
    Admitted,
    Undispatched,
>(
    port: &Port,
    scope: &WorkScope<'_>,
    parent: &'a Parent,
    observe: impl FnOnce(&'a Parent) -> Observed,
    active_epoch: Epoch,
    admitted_operation: Admitted,
    undispatched: Undispatched,
) -> Result<Option<RenewableReceiver<Parent>>, Failure>
where
    Port: for<'r> ReceiverConfirmationPort<CustodyRequest<'r, Parent>, Error = Failure>,
    Parent: Clone + Sync,
    Observed: ReceiverTargetParent,
    Epoch: AsyncFn(&Port, &Parent) -> Result<u64, Failure>,
    Admitted: AsyncFn(&Port, &Parent) -> Result<Option<OperationContext>, Failure>,
    Undispatched:
        AsyncFn(&Port, &WorkScope<'_>, &OperationContext) -> Result<Option<Instant>, Failure>,
{
    let deadline = Instant::now() + CONFIRMATION_BUDGET;
    let (sandbox, status, lease) = observed(parent, observe);
    let (confirmed, custody) = match workspace_receiver_route(status) {
        WorkspaceReceiverRoute::ActiveEpoch => {
            let observed_epoch = tokio::time::timeout_at(deadline, active_epoch(port, parent))
                .await
                .map_err(|_| port.custody_timeout())??;
            let purpose = ActiveReceiverPurpose::Workspace;
            let request = CustodyRequest::Active {
                sandbox: parent,
                observed_epoch,
                purpose,
            };
            (
                confirm_receiver(port, scope, request, deadline).await?,
                PinnedCustody::Active(purpose),
            )
        }
        WorkspaceReceiverRoute::ExecutingCreate => {
            if !scope_contains(scope, &sandbox) {
                return Ok(None);
            }
            let Some(ctx) =
                executing_create(port, parent, &sandbox, lease, deadline, &admitted_operation)
                    .await?
            else {
                return Ok(None);
            };
            if undispatched_create(port, scope, &ctx, deadline, &undispatched)
                .await?
                .is_some()
            {
                return Ok(None);
            }
            (
                confirm_receiver(port, scope, CustodyRequest::Operation(&ctx), deadline).await?,
                PinnedCustody::Operation(Box::new(ctx)),
            )
        }
        WorkspaceReceiverRoute::Refuse => return Ok(None),
    };
    Ok(confirmed.map(|confirmed| RenewableReceiver {
        receiver: confirmed.receiver,
        pin: ReceiverPin {
            sandbox,
            parent: parent.clone(),
            custody,
            target: confirmed.grant.target,
            write_fence: confirmed.grant.write_fence,
            placement_revision: scope.placement_revision,
        },
    }))
}

/// The identity, status and lease of the record at one observation.
// formal: no decision — Copy the identity, status and lease of the exact record.
fn observed<'a, Parent, Observed: ReceiverTargetParent>(
    parent: &'a Parent,
    observe: impl FnOnce(&'a Parent) -> Observed,
) -> (SandboxId, SandboxStatus, Option<ActiveOpLease>) {
    let target = observe(parent);
    let record = target.record();
    (record.id.clone(), record.status, record.lease.cloned())
}

/// The admitted Create operation executing on this Provisioning parent.
/// A successor, rollback or other operation never lends its owner.
// formal: core — Gate the bounded store read with provisioning_create and match the committed pin. | receiver::provisioning_readback
async fn executing_create<Port, Parent, Failure, Admitted>(
    port: &Port,
    parent: &Parent,
    sandbox: &SandboxId,
    pinned: Option<ActiveOpLease>,
    deadline: Instant,
    admitted_operation: &Admitted,
) -> Result<Option<OperationContext>, Failure>
where
    Port: for<'r> ReceiverConfirmationPort<CustodyRequest<'r, Parent>, Error = Failure>,
    Parent: Sync,
    Admitted: AsyncFn(&Port, &Parent) -> Result<Option<OperationContext>, Failure>,
{
    let Some(pinned) = pinned else {
        return Ok(None);
    };
    if !provisioning_create(pinned.op_kind, pinned.phase) {
        return Ok(None);
    }
    let admitted = tokio::time::timeout_at(deadline, admitted_operation(port, parent))
        .await
        .map_err(|_| port.custody_timeout())??;
    let Some(ctx) = admitted else {
        return Ok(None);
    };
    let same = provisioning_readback(
        sandbox.as_str(),
        &pinned,
        ctx.sandbox_id.as_str(),
        &ctx.lease,
    );
    Ok(same.then_some(ctx))
}

/// Renew the pinned receiver at its own epoch before `previous`, the
/// deadline already acknowledged. Returns the new deadline only when the
/// grant was proved both before the confirmation and after its
/// acknowledgement. Nothing here reserves a grant or advances an epoch.
// formal: core — Keep the original placement around the Runner refresh of the installed lease. | receiver::receiver_owner_echo_matches
pub async fn renew<Port, Parent, Failure>(
    port: &Port,
    scope: &WorkScope<'_>,
    renewable: &RenewableReceiver<Parent>,
    previous: Instant,
) -> Result<Option<Instant>, Failure>
where
    Port: for<'r> ReceiverConfirmationPort<CustodyRequest<'r, Parent>, Error = Failure>,
    Parent: Sync,
{
    let pin = &renewable.pin;
    if !receiver_owner_echo_matches(
        pin.target.borrowed_owner(),
        owner_token(&renewable.receiver.acknowledgement.owner),
    ) || receiver_send_action(ReceiverSendObservation::Handle {
        pinned: pin.target.handle.as_str(),
        requested: renewable.receiver.handle.as_str(),
    }) != ReceiverSendAction::ReadPlacement
        || !renewable.placed(scope)
    {
        return Ok(None);
    }
    let grant = ReceiverGrant {
        target: pin.target.clone(),
        write_fence: pin.write_fence,
        until: previous,
    };
    let request = match &pin.custody {
        PinnedCustody::Active(purpose) => CustodyRequest::Active {
            sandbox: &pin.parent,
            observed_epoch: pin.target.epoch,
            purpose: *purpose,
        },
        // Both grant proofs reread the live operation, permitting
        // only an extension of this exact lease.
        PinnedCustody::Operation(pinned) => CustodyRequest::Operation(pinned),
    };
    refresh_receiver(port, scope, request, &grant, renewable.receiver.lease).await
}

/// The initial confirmation already fixed this receiver's identity. Reprove
/// that exact binding on the live operation row before and after the exchange.
// formal: core — Require the claim's shard and a valid acknowledged owner before the Runner refresh. | routing::takeover_scope_contains
pub async fn renew_operation<Port, Parent, Failure>(
    port: &Port,
    scope: &WorkScope<'_>,
    claim: &OperationContext,
    receiver: &ConfirmedSandboxReceiver,
    previous: Instant,
) -> Result<Option<Instant>, Failure>
where
    Port: for<'r> ReceiverConfirmationPort<CustodyRequest<'r, Parent>, Error = Failure>,
    Parent: Sync,
{
    let owner = &receiver.acknowledgement.owner;
    if !scope_contains(scope, &claim.sandbox_id)
        || owner.validate().is_err()
        || receiver.handle.as_str().is_empty()
    {
        return Ok(None);
    }
    let grant = ReceiverGrant {
        target: ReceiverTarget {
            handle: receiver.handle.clone(),
            runtime: owner.runtime.clone(),
            member: owner.instance_id.clone(),
            epoch: owner.epoch,
        },
        write_fence: claim.lease.op_fence,
        until: previous,
    };
    let request = CustodyRequest::Operation(claim);
    refresh_receiver(port, scope, request, &grant, receiver.lease).await
}

#[cfg(test)]
mod tests;
