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
use cma_sandbox_domain::{placement::WorkScope, status::SandboxStatus};
use cma_types::{sandbox_shard_id, SandboxId};
use tokio::time::Instant;

use super::{
    scope_contains, undispatched_create, ActiveReceiverPurpose, CustodyRequest,
    ReceiverCustodyPort, CONFIRMATION_BUDGET,
};
use crate::{
    fenced_timeout::OperationContext,
    receiver::{
        confirmation::{confirm_receiver, owner_token, refresh_receiver, ReceiverGrant},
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
/// same placement revision. A pin alone authorizes nothing: every renewal
/// reads its grant in the Store before and after the exchange.
pub struct ReceiverPin<Parent> {
    pub sandbox: SandboxId,
    pub parent: Parent,
    pub custody: PinnedCustody,
    pub target: ReceiverTarget,
    pub write_fence: u64,
    pub placement_revision: u64,
}

pub enum PinnedCustody {
    /// The Active Sandbox's independent receiver grant.
    Active(ActiveReceiverPurpose),
    /// The executing Create operation that bootstraps a Provisioning Sandbox.
    /// Its own worker renews the operation lease; renewal proves it again.
    Operation(Box<OperationContext>),
}

/// A Workspace receiver with the pin its renewal proves again.
pub struct RenewableReceiver<Parent> {
    pub receiver: ConfirmedSandboxReceiver,
    pub pin: ReceiverPin<Parent>,
}

/// Custody that renews the Workspace receivers it confirmed.
pub trait WorkspaceReceiverRenewal<Parent>: Sync {
    type Error: Display;

    /// Return the new deadline only when the pinned grant was proved both
    /// before and after the confirmation.
    fn renew_pinned(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableReceiver<Parent>,
        previous: Instant,
    ) -> impl Future<Output = Result<Option<Instant>, Self::Error>> + Send;
}

impl<Parent: Sync> RenewableReceiver<Parent> {
    /// Whether `scope` is still the placement this receiver was confirmed
    /// under: the same member, owning the Sandbox's bucket, at the same
    /// placement revision. A bucket lost and regained carries a newer
    /// revision, even when a membership watch coalesces the loss and regain.
    // formal: core — Resolve the pinned Sandbox shard and test the member and placement revision. | routing::renewal_scope_matches
    pub fn placed(&self, scope: &WorkScope<'_>) -> bool {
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
        Custody: WorkspaceReceiverRenewal<Parent> + ?Sized,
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
        Custody: WorkspaceReceiverRenewal<Parent> + ?Sized,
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
        Custody: WorkspaceReceiverRenewal<Parent> + ?Sized,
    {
        let renewed = {
            let view = routing.snapshot(Instant::now());
            let Some(scope) = view.as_ref().and_then(|view| view.work_scope()) else {
                return Err(("its placement is unavailable", None));
            };
            if !self.placed(&scope) {
                return Err(("its placement changed", None));
            }
            custody.renew_pinned(&scope, self, previous).await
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
// formal: core — Read the exact status, then use its checked route before reading the existing receiver grant. | receiver::workspace_receiver_route
pub async fn confirm_renewable_workspace<Port: ReceiverCustodyPort>(
    port: &Port,
    scope: &WorkScope<'_>,
    parent: &Port::Parent,
) -> Result<Option<RenewableReceiver<Port::Parent>>, Port::Failure> {
    let deadline = Instant::now() + CONFIRMATION_BUDGET;
    let (sandbox, status) = observed::<Port>(parent);
    let (confirmed, custody) = match workspace_receiver_route(status) {
        WorkspaceReceiverRoute::ActiveEpoch => {
            let read = port.active_receiver_epoch(parent);
            let observed_epoch = tokio::time::timeout_at(deadline, read)
                .await
                .map_err(|_| Port::deadline_passed())??;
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
            let Some(ctx) = executing_create(port, parent, deadline).await? else {
                return Ok(None);
            };
            if undispatched_create(port, scope, &ctx, deadline)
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

/// The identity and status of the record at one observation.
// formal: no decision — Copy the identity and status of the exact record.
fn observed<Port: ReceiverCustodyPort>(parent: &Port::Parent) -> (SandboxId, SandboxStatus) {
    let target = Port::target(parent);
    let record = target.record();
    (record.id.clone(), record.status)
}

/// The admitted Create operation executing on this Provisioning parent.
/// A successor, rollback or other operation never lends its owner.
// formal: core — Gate the bounded store read with provisioning_create and match the committed pin. | receiver::provisioning_readback
async fn executing_create<Port: ReceiverCustodyPort>(
    port: &Port,
    parent: &Port::Parent,
    deadline: Instant,
) -> Result<Option<OperationContext>, Port::Failure> {
    let (sandbox, pinned) = {
        let target = Port::target(parent);
        let record = target.record();
        (record.id.clone(), record.lease.cloned())
    };
    let Some(pinned) = pinned else {
        return Ok(None);
    };
    if !provisioning_create(pinned.op_kind, pinned.phase) {
        return Ok(None);
    }
    let admitted = tokio::time::timeout_at(deadline, port.admitted_operation(parent))
        .await
        .map_err(|_| Port::deadline_passed())??;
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
pub async fn renew<Port: ReceiverCustodyPort>(
    port: &Port,
    scope: &WorkScope<'_>,
    renewable: &RenewableReceiver<Port::Parent>,
    previous: Instant,
) -> Result<Option<Instant>, Port::Failure> {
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
pub async fn renew_operation<Port: ReceiverCustodyPort>(
    port: &Port,
    scope: &WorkScope<'_>,
    claim: &OperationContext,
    receiver: &ConfirmedSandboxReceiver,
    previous: Instant,
) -> Result<Option<Instant>, Port::Failure> {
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
