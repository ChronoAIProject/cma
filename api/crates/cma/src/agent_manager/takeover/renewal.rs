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
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::WorkspaceReceiverCustody;
use cma_operation_runner::receiver::confirmation::{owner_token, refresh_receiver};
use cma_operation_runner::receiver::renewing_send::send_renewing;
use cma_operation_runner::receiver::{
    provisioning_create, provisioning_readback, receiver_owner_echo_matches,
    workspace_receiver_route, WorkspaceReceiverRoute,
};
use cma_operation_runner::routing::renewal_scope_matches;

/// The exact grant a receiver was confirmed under. Renewal proves this same
/// parent snapshot, member, epoch, runtime, handle and fence again, under the
/// same placement revision.
pub(crate) struct ReceiverPin {
    parent: Sandbox,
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

/// A Workspace receiver with the pin its renewal proves again.
pub(crate) struct RenewableSandboxReceiver {
    pub(crate) receiver: ConfirmedSandboxReceiver,
    pub(crate) pin: ReceiverPin,
}

impl RenewableSandboxReceiver {
    /// Whether `scope` is still the placement this receiver was confirmed
    /// under: the same member, owning the Sandbox's bucket, at the same
    /// placement revision. A bucket lost and regained carries a newer
    /// revision, even when a membership watch coalesces the loss and regain.
    // formal: core — Resolve the pinned Sandbox shard and test the member and placement revision. | routing::renewal_scope_matches
    pub(crate) fn placed(&self, scope: &WorkScope<'_>) -> bool {
        renewal_scope_matches(
            scope,
            &self.pin.target.member,
            self.pin.placement_revision,
            sandbox_shard_id(self.pin.parent.id.as_str()),
        )
    }

    /// A receiver pinned to its own acknowledged owner on `parent`, for test
    /// custody without durable grants. Its renewal is that custody's own.
    #[cfg(test)]
    pub(crate) fn pinned_for_tests(
        receiver: ConfirmedSandboxReceiver,
        parent: &Sandbox,
        placement_revision: u64,
    ) -> Self {
        let owner = &receiver.acknowledgement.owner;
        let target = ReceiverTarget {
            handle: receiver.handle.clone(),
            runtime: owner.runtime.clone(),
            member: owner.instance_id.clone(),
            epoch: owner.epoch,
        };
        Self {
            pin: ReceiverPin {
                parent: parent.clone(),
                custody: PinnedCustody::Active(ActiveReceiverPurpose::Workspace),
                target,
                write_fence: 0,
                placement_revision,
            },
            receiver,
        }
    }

    /// Send `effect`, renewing through `custody` while the current placement
    /// is the one this receiver was confirmed under. Each renewal checks the
    /// placement before it starts and again after its postproof; another
    /// placement, like a lost grant, ends the attempt at once.
    pub(crate) async fn send_placed<F: Future>(
        &self,
        custody: &dyn WorkspaceReceiverCustody,
        routing: &DispatchRouting,
        handle: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        let placed = || {
            routing
                .snapshot(Instant::now())
                .is_some_and(|view| view.work_scope().is_some_and(|scope| self.placed(&scope)))
        };
        self.receiver
            .send_renewing(handle, effect, |previous| async move {
                let renewed = {
                    let view = routing.snapshot(Instant::now());
                    let Some(scope) = view.as_ref().and_then(|view| view.work_scope()) else {
                        return self.ended("its placement is unavailable", None);
                    };
                    if !self.placed(&scope) {
                        return self.ended("its placement changed", None);
                    }
                    custody
                        .renew_workspace_receiver(&scope, self, previous)
                        .await
                };
                match renewed {
                    Ok(Some(_)) if !placed() => self.ended("its placement changed", None),
                    Ok(Some(until)) => Some(until),
                    Ok(None) => self.ended("the grant was not proved again", None),
                    Err(error) => self.ended("custody was unavailable", Some(error)),
                }
            })
            .await
    }

    fn ended(&self, reason: &'static str, error: Option<SandboxStoreError>) -> Option<Instant> {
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
}

impl ConfirmedSandboxReceiver {
    /// Send `effect` as `send` does, renewing the receiver while it runs.
    ///
    /// `renew(previous)` returns the new acknowledged deadline, or `None` when
    /// the grant was not proved again before `previous`. A failed renewal ends
    /// the attempt at once: no reply is accepted after it. A reply that
    /// arrives while a renewal is in flight is held until that renewal and its
    /// postproof succeed under the previous deadline, and is discarded
    /// otherwise. A reply still pending at the deadline is abandoned. The
    /// remote effect may nevertheless have committed, so a retry must keep
    /// the original operation key.
    // formal: core — Supply the exact handle, acknowledgement, deadline and renewal action to the Runner. | receiver::renewing_send::send_renewing
    pub(crate) async fn send_renewing<F, R, Fut>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
        renew: R,
    ) -> Option<F::Output>
    where
        F: Future,
        R: FnMut(Instant) -> Fut,
        Fut: Future<Output = Option<Instant>>,
    {
        send_renewing(
            &self.handle,
            handle,
            &self.acknowledgement,
            self.valid_until,
            effect,
            renew,
        )
        .await
    }
}

impl DurableSandboxReceiverCustody {
    /// Confirm the receiver for one Workspace mutation and pin its grant:
    /// an Active Sandbox's independent receiver, or the receiver of the
    /// executing Create operation that bootstraps a Provisioning Sandbox.
    // formal: core — Read the exact status, then use its checked route before reading the existing receiver grant. | receiver::workspace_receiver_route
    pub(super) async fn confirm_renewable_workspace(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        let deadline = Instant::now() + CONFIRMATION_BUDGET;
        let (confirmed, custody) = match workspace_receiver_route(sandbox.status) {
            WorkspaceReceiverRoute::ActiveEpoch => {
                let observed_epoch =
                    tokio::time::timeout_at(deadline, self.store.active_receiver_epoch(sandbox))
                        .await
                        .map_err(|_| custody_timeout())??;
                let purpose = ActiveReceiverPurpose::Workspace;
                let request = CustodyRequest::Active {
                    sandbox,
                    observed_epoch,
                    purpose,
                };
                (
                    self.confirm(scope, request, deadline).await?,
                    PinnedCustody::Active(purpose),
                )
            }
            WorkspaceReceiverRoute::ExecutingCreate => {
                if !scope_contains(scope, &sandbox.id) {
                    return Ok(None);
                }
                let Some(ctx) = self.executing_create(sandbox, deadline).await? else {
                    return Ok(None);
                };
                if self
                    .undispatched_create(scope, &ctx, deadline)
                    .await?
                    .is_some()
                {
                    return Ok(None);
                }
                (
                    self.confirm(scope, CustodyRequest::Operation(&ctx), deadline)
                        .await?,
                    PinnedCustody::Operation(Box::new(ctx)),
                )
            }
            WorkspaceReceiverRoute::Refuse => return Ok(None),
        };
        Ok(confirmed.map(|confirmed| RenewableSandboxReceiver {
            receiver: confirmed.receiver,
            pin: ReceiverPin {
                parent: sandbox.clone(),
                custody,
                target: confirmed.target,
                write_fence: confirmed.write_fence,
                placement_revision: scope.placement_revision,
            },
        }))
    }

    /// The admitted Create operation executing on this Provisioning parent.
    /// A successor, rollback or other operation never lends its owner.
    // formal: core — Gate the bounded store read with provisioning_create and match the committed pin. | receiver::provisioning_readback
    async fn executing_create(
        &self,
        sandbox: &Sandbox,
        deadline: Instant,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        let Some(pinned) = sandbox
            .operation_lease()
            .filter(|lease| provisioning_create(lease.op_kind, lease.phase))
        else {
            return Ok(None);
        };
        Ok(
            tokio::time::timeout_at(deadline, self.store.admitted_operation(sandbox))
                .await
                .map_err(|_| custody_timeout())??
                .filter(|ctx| {
                    provisioning_readback(
                        sandbox.id.as_str(),
                        pinned,
                        ctx.sandbox_id.as_str(),
                        &ctx.lease,
                    )
                }),
        )
    }

    /// Renew the pinned receiver at its own epoch before `previous`, the
    /// deadline already acknowledged. Returns the new deadline only when the
    /// grant was proved both before the confirmation and after its
    /// acknowledgement. Nothing here reserves a grant or advances an epoch.
    // formal: core — Keep the original placement and previous acknowledgement deadline around the Runner refresh. | receiver::receiver_owner_echo_matches
    pub(super) async fn renew(
        &self,
        scope: &WorkScope<'_>,
        renewable: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let pin = &renewable.pin;
        let owner = pin.target.owner();
        if !receiver_owner_echo_matches(
            owner_token(&owner),
            owner_token(&renewable.receiver.acknowledgement.owner),
        ) || receiver_send_action(ReceiverSendObservation::Handle {
            pinned: pin.target.handle.as_str(),
            requested: renewable.receiver.handle.as_str(),
        }) != ReceiverSendAction::ReadPlacement
            || !renewable.placed(scope)
            || !receiver_window_live(
                previous
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            )
        {
            return Ok(None);
        }
        let grant = ReceiverGrant {
            target: pin.target.clone(),
            write_fence: pin.write_fence,
            until: previous,
        };
        tokio::time::timeout_at(previous, async {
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
            refresh_receiver(self, scope, request, &grant, owner, previous).await
        })
        .await
        .map_err(|_| custody_timeout())?
    }
}

#[cfg(test)]
#[path = "renewal_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "renewal_tests.rs"]
mod tests;
