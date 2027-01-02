//! Same-epoch renewal of the confirmed Sandbox receiver while an operation or
//! Workspace mutation outlasts the receiver lease.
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
use cma_core_store::legacy_sandbox::rules::ordinary_decoded_row;
use cma_operation_runner::receiver::{provisioning_create, provisioning_readback};
use cma_operation_runner::receiver_claim_rules::{
    created_receiver_lent, later_deadline, receiver_parent, renewal_answer, renewal_placement,
    renewed_send, reply_waits, ReceiverParent, RenewalAnswer, RenewedSend,
};
use cma_operation_runner::receiver_custody_rules::{
    operation_renewal_admitted, pinned_renewal_admitted, pinned_renewal_starts, renewal_due_at,
};
use cma_operation_runner::receiver_renewal::{
    accepts_pinned_receiver_offer, pinned_renewal_challenge, renewal_deadline, renewal_lead_ms,
};
use cma_operation_runner::routing::renewal_scope_matches;
use cma_sandbox_ops::revive_acquisition::STARTUP_RECEIVER_REFRESH_MS;
use std::pin::Pin;

/// How long before the acknowledged deadline a renewal starts: once a third
/// of the lease has passed since the challenge that began it. The schedule
/// follows that deadline, not when the send began or the last acknowledgement
/// arrived, so two thirds of the lease remain for the renewal's own round
/// trips, and a lease already that far gone renews at once.
// formal: no decision — Subtract the lead from the deadline on the local clock. | Tokio clock | The time is chosen by cma_operation_runner::receiver_custody_rules::renewal_due_at.
fn renewal_due(valid_until: Instant, lease: SandboxReceiverLease) -> Instant {
    renewal_due_at(
        valid_until.checked_sub(Duration::from_millis(renewal_lead_ms(lease))),
        Instant::now(),
    )
}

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
    // formal: blocked — Send the effect and renew its receiver under the current placement. | Async custody, routing view and Tokio clock | Decided by cma_operation_runner::routing::renewal_scope_matches, cma_operation_runner::receiver_claim_rules::renewal_placement and cma_operation_runner::receiver_claim_rules::renewal_answer. | agent_manager::takeover::renewal::tests::a_bucket_lost_and_regained_at_a_newer_revision_ends_the_old_call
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
                    let scope = view.as_ref().and_then(|view| view.work_scope());
                    let placement =
                        renewal_placement(scope.as_ref().map(|scope| self.placed(scope)));
                    if let Err(reason) = placement {
                        return self.ended(reason, None);
                    }
                    let scope = scope?;
                    custody
                        .renew_workspace_receiver(&scope, self, previous)
                        .await
                };
                match renewal_answer(renewed, placed()) {
                    RenewalAnswer::Continue(until) => Some(until),
                    RenewalAnswer::PlacementChanged => self.ended("its placement changed", None),
                    RenewalAnswer::NotProved => self.ended("the grant was not proved again", None),
                    RenewalAnswer::Unavailable(error) => {
                        self.ended("custody was unavailable", Some(error))
                    }
                }
            })
            .await
    }

    // formal: no decision — Write the reason to the log and give no deadline. | Log | One constant answer. The reason comes from cma_operation_runner::receiver_claim_rules::renewal_answer.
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
    // formal: blocked — Wait for the deadline first, then for the renewal, then for the reply. | Tokio select and clock | Decided by cma_operation_runner::receiver::receiver_send_action, cma_operation_runner::receiver::receiver_window_live, cma_operation_runner::receiver_claim_rules::renewed_send, cma_operation_runner::receiver_claim_rules::reply_waits and cma_operation_runner::receiver_claim_rules::later_deadline. | agent_manager::takeover::renewal::tests::a_reply_held_during_the_postproof_is_discarded_when_the_grant_is_lost
    pub(crate) async fn send_renewing<F, R, Fut>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
        mut renew: R,
    ) -> Option<F::Output>
    where
        F: Future,
        R: FnMut(Instant) -> Fut,
        Fut: Future<Output = Option<Instant>>,
    {
        let requested = receiver_send_action(ReceiverSendObservation::Handle {
            pinned: self.handle.as_str(),
            requested: handle.as_str(),
        });
        let remaining = self.valid_until.saturating_duration_since(Instant::now());
        if !matches!(requested, ReceiverSendAction::ReadPlacement)
            || !receiver_window_live(remaining.as_nanos())
        {
            return None;
        }
        let mut valid_until = self.valid_until;
        let mut next_renewal = renewal_due(valid_until, self.lease);
        let mut renewal: Option<(Instant, Pin<Box<Fut>>)> = None;
        let mut reply: Option<F::Output> = None;
        let effect = with_acknowledged_sandbox_owner(handle, &self.acknowledgement, effect);
        tokio::pin!(effect);
        loop {
            // The deadline, then a renewal outcome, then a reply.
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(valid_until) => {
                    let owner = &self.acknowledgement.owner;
                    tracing::warn!(
                        sandbox_id = %owner.runtime.sandbox_id,
                        owner_epoch = owner.epoch,
                        renewal_in_flight = renewal.is_some(),
                        reply_held = reply.is_some(),
                        "Sandbox receiver lease deadline expired before renewal completed"
                    );
                    return None;
                }
                (renewed, started) = async {
                    let (started, pending) = renewal.as_mut().expect("renewal in flight");
                    (pending.await, *started)
                },
                    if renewal.is_some() =>
                {
                    renewal = None;
                    // A lost grant ends the attempt and discards any held reply.
                    let next = renewed_send(renewed, reply.is_some());
                    if matches!(next, RenewedSend::End) {
                        return None;
                    }
                    let owner = &self.acknowledgement.owner;
                    tracing::debug!(
                        sandbox_id = %owner.runtime.sandbox_id,
                        owner_epoch = owner.epoch,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        available_ms = valid_until.saturating_duration_since(started).as_millis() as u64,
                        reply_held = reply.is_some(),
                        "Sandbox receiver renewal completed"
                    );
                    match next {
                        RenewedSend::End => return None,
                        RenewedSend::ReturnReply => return reply,
                        RenewedSend::Wait(until) => {
                            let extension = until.saturating_duration_since(valid_until);
                            valid_until = later_deadline(valid_until, until, extension.as_nanos());
                            next_renewal = renewal_due(valid_until, self.lease);
                        }
                    }
                }
                output = &mut effect, if reply.is_none() => {
                    if !reply_waits(renewal.is_some()) {
                        return Some(output);
                    }
                    reply = Some(output);
                }
                () = tokio::time::sleep_until(next_renewal),
                    if renewal.is_none() && reply.is_none() =>
                {
                    renewal = Some((Instant::now(), Box::pin(renew(valid_until))));
                }
            }
        }
    }
}

impl DurableSandboxReceiverCustody {
    /// Confirm the receiver for one Workspace mutation and pin its grant:
    /// an Active Sandbox's independent receiver, or the receiver of the
    /// executing Create operation that bootstraps a Provisioning Sandbox.
    // formal: blocked — Read the custody that the status of the parent names, then confirm its receiver within one budget. | Async custody and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::receiver_parent and cma_operation_runner::receiver_claim_rules::created_receiver_lent. | agent_manager::takeover::renewal::tests::provisioning_renewal_proves_the_same_create_operation_and_epoch
    pub(super) async fn confirm_renewable_workspace(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        let deadline = Instant::now() + CONFIRMATION_BUDGET;
        let (confirmed, custody) = match receiver_parent(sandbox.status) {
            ReceiverParent::Active => {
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
            ReceiverParent::Creating => {
                if !scope_contains(scope, &sandbox.id) {
                    return Ok(None);
                }
                let Some(ctx) = self.executing_create(sandbox, deadline).await? else {
                    return Ok(None);
                };
                let undispatched = self.undispatched_create(scope, &ctx, deadline).await?;
                if !created_receiver_lent(undispatched.is_some()) {
                    return Ok(None);
                }
                (
                    self.confirm(scope, CustodyRequest::Operation(&ctx), deadline)
                        .await?,
                    PinnedCustody::Operation(Box::new(ctx)),
                )
            }
            ReceiverParent::NoReceiver => return Ok(None),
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
    // formal: blocked — Read the admitted operation of a pinned Create within one budget. | Async Store and Tokio clock | Decided by cma_operation_runner::receiver::provisioning_create and cma_operation_runner::receiver::provisioning_readback. | agent_manager::takeover::renewal::tests::provisioning_renewal_proves_the_same_create_operation_and_epoch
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

    /// Renew the pinned receiver at its own epoch before its acknowledged deadline.
    // formal: blocked — Renew the pinned receiver under its own custody. | Async clock and store | Admitted by cma_operation_runner::receiver_custody_rules::pinned_renewal_admitted. | agent_manager::takeover::renewal::tests::pinned_startup_renewal_stops_before_challenge_when_grant_is_short
    pub(super) async fn renew(
        &self,
        scope: &WorkScope<'_>,
        renewable: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let pin = &renewable.pin;
        if !pinned_renewal_admitted(
            owner_token(&renewable.receiver.acknowledgement.owner),
            pin.target.token(),
            renewable.receiver.handle.as_str(),
            pin.target.handle.as_str(),
            renewable.placed(scope),
        ) {
            return Ok(None);
        }
        let request = match &pin.custody {
            PinnedCustody::Active(purpose) => CustodyRequest::Active {
                sandbox: &pin.parent,
                observed_epoch: pin.target.epoch,
                purpose: *purpose,
            },
            PinnedCustody::Operation(pinned) => CustodyRequest::Operation(pinned),
        };
        let grant = ReceiverGrant {
            target: pin.target.clone(),
            write_fence: pin.write_fence,
            until: previous,
        };
        self.renew_pinned(scope, request, &grant, renewable.receiver.lease)
            .await
    }

    /// The initial confirmation already fixed this receiver's identity. Reprove
    /// that exact binding on the live operation row before and after the exchange.
    // formal: blocked — Renew the exact acknowledged receiver of a live operation. | Async store and transport | Admitted by cma_operation_runner::receiver_custody_rules::operation_renewal_admitted. | agent_manager::takeover::renewal::tests::pinned_startup_renewal_stops_before_challenge_when_grant_is_short
    pub(super) async fn renew_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let owner = &receiver.acknowledgement.owner;
        if !operation_renewal_admitted(
            scope_contains(scope, &claim.sandbox_id),
            owner.validate().is_ok(),
            receiver.handle.as_str(),
        ) {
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
        self.renew_pinned(
            scope,
            CustodyRequest::Operation(claim),
            &grant,
            receiver.lease,
        )
        .await
    }

    /// Refresh ownership under the exact live grant and original local deadline.
    /// The runtime starts its lease between dispatch and the challenge reply.
    // formal: blocked — Refresh the grant, exchange challenge and confirmation, then read the grant again. | Clock, database and HTTP | Decided by cma_operation_runner::receiver_custody_rules::pinned_renewal_starts, cma_operation_runner::receiver_custody_rules::carried_remaining, cma_operation_runner::receiver_renewal::pinned_renewal_challenge, cma_operation_runner::receiver_renewal::accepts_pinned_receiver_offer, cma_operation_runner::receiver_custody_rules::pinned_challenge, cma_operation_runner::receiver_custody_rules::same_owner and cma_operation_runner::receiver_renewal::renewal_deadline. | agent_manager::takeover::renewal::tests::pinned_startup_renewal_stops_before_challenge_when_grant_is_short
    async fn renew_pinned(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
        lease: SandboxReceiverLease,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let previous = grant.until;
        if !pinned_renewal_starts(
            previous
                .saturating_duration_since(Instant::now())
                .as_nanos(),
            scope.member_instance_id,
            &grant.target.member,
            request.matches(grant),
        ) {
            return Ok(None);
        }
        let owner = grant.target.owner();
        let acknowledgement = SandboxOwnerAcknowledgement {
            owner: owner.clone(),
        };
        let refresh = layer3_adapter::hosted::with_pinned_sandbox_owner_renewal(
            &grant.target.handle,
            &acknowledgement,
            async move {
                let Some(granted_until) = self.store.renew_grant(scope, request, grant).await?
                else {
                    return Ok(None);
                };
                let started = Instant::now();
                let remaining_ms =
                    carried_remaining(granted_until.saturating_duration_since(started).as_millis());
                let Some(startup_receiver) = pinned_renewal_challenge(
                    lease,
                    request.startup_eligible(),
                    remaining_ms,
                    STARTUP_RECEIVER_REFRESH_MS,
                ) else {
                    return Ok(None);
                };
                let challenge = self
                    .receiver
                    .challenge(&grant.target.handle, &owner, startup_receiver)
                    .await?;
                let received = Instant::now();
                let window = renewal_window(
                    started,
                    received,
                    received,
                    previous,
                    granted_until,
                    challenge.valid_for_ms,
                );
                match pinned_challenge(
                    accepts_pinned_receiver_offer(startup_receiver, challenge.valid_for_ms, lease),
                    owner_token(&owner),
                    owner_token(&challenge.owner),
                    &challenge.nonce,
                    window.is_some(),
                ) {
                    PinnedChallenge::Conflict => return Err(SandboxStoreError::Conflict),
                    PinnedChallenge::Stop => return Ok(None),
                    PinnedChallenge::Confirm => {}
                }
                let confirmation = SandboxOwnerConfirmation {
                    owner,
                    nonce: challenge.nonce,
                };
                let acknowledgement = self
                    .receiver
                    .confirm(&grant.target.handle, &confirmation)
                    .await?;
                if !same_owner(
                    owner_token(&acknowledgement.owner),
                    owner_token(&confirmation.owner),
                ) {
                    return Ok(None);
                }
                let Some(proved_until) = self.store.confirm_grant(scope, request, grant).await?
                else {
                    return Ok(None);
                };
                Ok(Some((
                    started,
                    received,
                    proved_until,
                    challenge.valid_for_ms,
                )))
            },
            |error| SandboxStoreError::Unavailable(error.to_string()),
        );
        let finished = tokio::time::timeout_at(previous, refresh)
            .await
            .map_err(|_| custody_timeout())??;
        Ok(
            finished.and_then(|(started, received, proved_until, advertised_ms)| {
                renewal_window(
                    started,
                    received,
                    Instant::now(),
                    previous,
                    proved_until,
                    advertised_ms,
                )
            }),
        )
    }
}

// formal: no decision — Measure every time from the start of the challenge. | Tokio clock | Decided by cma_core_store::legacy_sandbox::rules::ordinary_decoded_row and cma_operation_runner::receiver_renewal::renewal_deadline. A time before the start passes through as no window.
pub(super) fn renewal_window(
    started: Instant,
    received: Instant,
    now: Instant,
    previous: Instant,
    grant_until: Instant,
    advertised_ms: u64,
) -> Option<Instant> {
    let offsets = |sample: Instant| {
        ordinary_decoded_row(u64::try_from(
            sample.checked_duration_since(started)?.as_nanos(),
        ))
    };
    let deadline = renewal_deadline(
        0,
        offsets(received)?,
        offsets(now)?,
        offsets(previous)?,
        offsets(grant_until)?,
        advertised_ms,
    )?;
    started.checked_add(Duration::from_nanos(deadline))
}

#[cfg(test)]
#[path = "renewal_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "renewal_tests.rs"]
mod tests;
