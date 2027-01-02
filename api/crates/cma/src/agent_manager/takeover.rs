use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget},
    SandboxReceiverCustody, WorkspaceReceiverCustody,
};
use crate::store::ActiveReceiverPurpose;
use cma_operation_runner::fenced_timeout::receiver_authority_rules::SandboxOwnerToken;
use cma_operation_runner::receiver::{
    receiver_send_action, receiver_window_live, ReceiverGrantCustody, ReceiverGrantObservation,
    ReceiverSendAction, ReceiverSendObservation,
};
use cma_operation_runner::receiver_custody_rules::{
    carried_remaining, challenge_covered, confirmable_grant, custody_grant_matches,
    pinned_challenge, same_owner, same_receiver, unclaimed_allocation, GrantSource, GrantSubject,
    PinnedChallenge,
};
use cma_operation_runner::routing::takeover_scope_contains;
use cma_sandbox_ops::revive_acquisition::startup_receiver_opt_in;
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{store::SandboxStoreError, Sandbox},
    sandbox_shard_id, SandboxId,
};
use layer3_adapter::{
    hosted::with_acknowledged_sandbox_owner,
    owner_protocol::{
        sandbox_receiver_offer, SandboxOwnerAcknowledgement, SandboxOwnerChallenge,
        SandboxOwnerConfirmation, SandboxReceiverLease, SandboxTransportOwner,
        SANDBOX_RECEIVER_LEASE_MS,
    },
    RuntimeHandle,
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

mod mongo;
#[cfg(test)]
pub(crate) mod receiver_gate_port;
mod renewal;
mod startup_rules;
mod targets;
#[cfg(test)]
mod tests;

pub(crate) use mongo::MongoOperationGrant;
use mongo::{earlier, live, takeover_target};
pub(crate) use renewal::RenewableSandboxReceiver;
use startup_rules::startup_receiver_candidate;
use targets::ReceiverTarget;

const CONFIRMATION_BUDGET: Duration = Duration::from_millis(1_500);

#[derive(Clone, Copy)]
pub(crate) enum CustodyRequest<'a> {
    Operation(&'a OperationContext),
    Active {
        sandbox: &'a Sandbox,
        observed_epoch: u64,
        purpose: ActiveReceiverPurpose,
    },
}

impl CustodyRequest<'_> {
    // formal: core — Project an actual numbered operation into the startup receiver rule. | startup_rules::startup_receiver_candidate
    fn startup_eligible(self) -> bool {
        let operation = match self {
            Self::Operation(ctx) => Some((
                matches!(ctx.resource, OperationResource::Sandbox),
                ctx.lease.phase,
                ctx.lease.op_kind,
            )),
            Self::Active { .. } => None,
        };
        startup_receiver_candidate(operation)
    }

    // formal: core — Borrow the Sandbox identity of the request. | Operation context and Sandbox record | A plain projection of both cases. | cma_operation_runner::receiver_custody_rules::custody_grant_matches
    fn sandbox_id(&self) -> &SandboxId {
        match self {
            Self::Operation(ctx) => &ctx.sandbox_id,
            Self::Active { sandbox, .. } => &sandbox.id,
        }
    }

    // formal: core — Project the grant and the custody of this request. | Operation context and Sandbox record | Also decided by cma_operation_runner::receiver_custody_rules::grant_subject_named and cma_operation_runner::receiver_custody_rules::same_receiver. | cma_operation_runner::receiver_custody_rules::custody_grant_matches
    fn matches(&self, grant: &ReceiverGrant) -> bool {
        let target = &grant.target;
        let (custody, subject) = match self {
            Self::Operation(ctx) => (
                ReceiverGrantCustody::Operation {
                    member: &ctx.lease.owner_member,
                    epoch: ctx.owner_epoch,
                    fence: ctx.lease.op_fence,
                },
                GrantSubject::Operation {
                    kind: ctx.lease.op_kind,
                    phase: ctx.lease.phase,
                    generation: ctx.runtime_generation,
                    source: grant_source(ctx, target),
                },
            ),
            Self::Active {
                sandbox,
                observed_epoch,
                ..
            } => (
                ReceiverGrantCustody::Active {
                    observed_epoch: *observed_epoch,
                },
                GrantSubject::Active {
                    committed: same_receiver(
                        ReceiverTarget::active(sandbox, &target.member, target.epoch)
                            .as_ref()
                            .map(ReceiverTarget::named),
                        target.named(),
                    ),
                },
            ),
        };
        custody_grant_matches(
            self.sandbox_id().as_str(),
            custody,
            ReceiverGrantObservation {
                sandbox: &target.runtime.sandbox_id,
                member: &target.member,
                epoch: target.epoch,
                fence: grant.write_fence,
                generation: target.runtime.generation,
                boot: &target.runtime.boot_id,
                home: &target.runtime.home_identity,
            },
            subject,
        )
    }
}

// formal: core — Name the source that the operation fences, with both comparisons of a retained runtime. | Operation context | Also decided by cma_operation_runner::receiver_custody_rules::same_receiver and cma_operation_runner::receiver::matches_revive_replacement. | cma_operation_runner::receiver_custody_rules::grant_subject_named
fn grant_source(ctx: &OperationContext, target: &ReceiverTarget) -> GrantSource {
    match &ctx.quiescence_target {
        QuiescenceTarget::RetainedRuntime { .. } => GrantSource::RetainedRuntime {
            recorded: same_receiver(
                ReceiverTarget::retained_operation(ctx)
                    .as_ref()
                    .map(ReceiverTarget::named),
                target.named(),
            ),
            replacement: ReceiverTarget::matches_revive_replacement(
                ctx,
                target.handle.as_str(),
                &target.runtime.boot_id,
                &target.runtime.home_identity,
            ),
        },
        QuiescenceTarget::Allocation { .. } => GrantSource::Allocation,
        QuiescenceTarget::AgentSlot { .. } => GrantSource::AgentSlot,
    }
}

// formal: no decision — Borrow every field of the transport owner. | Wire token | Used only for the comparison of cma_operation_runner::receiver_custody_rules::same_owner.
fn owner_token(owner: &SandboxTransportOwner) -> SandboxOwnerToken<'_> {
    SandboxOwnerToken {
        protocol: owner.protocol,
        member: &owner.instance_id,
        epoch: owner.epoch,
        sandbox: &owner.runtime.sandbox_id,
        generation: owner.runtime.generation,
        boot: &owner.runtime.boot_id,
        home: &owner.runtime.home_identity,
    }
}

pub(crate) struct ReceiverGrant {
    pub(crate) target: ReceiverTarget,
    pub(crate) write_fence: u64,
    pub(crate) until: Instant,
}

#[async_trait::async_trait]
pub(crate) trait ReceiverGrantStore: Send + Sync {
    /// Observe the committed operation lease, or reserve an independent active
    /// grant under the exact incumbent CAS. Resolve an ambiguous commit by
    /// exact readback before returning. Routing alone supplies no authority.
    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError>;

    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError>;

    /// The Sandbox's committed receiver epoch, zero before one was established.
    async fn active_receiver_epoch(&self, sandbox: &Sandbox) -> Result<u64, SandboxStoreError>;

    /// The Sandbox's admitted, executing major operation, read with majority.
    async fn admitted_operation(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError>;

    /// Use a fresh durable read of the exact grant, lease, parent binding and
    /// member. Return the conservative local deadline of that observation.
    async fn confirm_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError>;

    /// Extend the exact still-live grant at its own epoch, never reserving
    /// another, and return the conservative local deadline of the result.
    async fn renew_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError>;
}

#[async_trait::async_trait]
pub(crate) trait SandboxEpochReceiver: Send + Sync {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError>;

    /// Return the exact acknowledgement of persisted ownership on the
    /// challenged boot. A lost reply needs another fresh challenge.
    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError>;
}

/// Authority for one exact receiver, bounded by its installed lease.
pub(crate) struct ConfirmedSandboxReceiver {
    pub(crate) handle: RuntimeHandle,
    pub(crate) acknowledgement: SandboxOwnerAcknowledgement,
    pub(crate) valid_until: Instant,
    pub(crate) lease: SandboxReceiverLease,
}

impl ConfirmedSandboxReceiver {
    #[cfg(test)]
    pub(crate) fn renewed_deadline_for_test(
        &self,
        renewed: &Self,
        previous: Instant,
        placed: bool,
    ) -> Option<Instant> {
        let now = Instant::now();
        (placed
            && renewed.handle == self.handle
            && renewed.acknowledgement == self.acknowledgement
            && renewed.lease == self.lease
            && now < previous
            && now < renewed.valid_until)
            .then_some(renewed.valid_until)
    }

    /// Send `effect` on this exact receiver as its acknowledged owner, bounded
    /// by the receiver lease as the Sandbox sender bounds its sends. Nothing is
    /// sent once the lease has passed, and an effect still pending at
    /// `valid_until`, binding and endpoint lookup included, is abandoned.
    // formal: blocked — Send on the exact receiver and stop at its deadline first. | Tokio select and clock | Decided by cma_operation_runner::receiver::receiver_send_action and cma_operation_runner::receiver::receiver_window_live. | agent_manager::takeover::renewal::tests::an_unrenewed_effect_is_abandoned_at_its_first_lease
    pub(crate) async fn send<F: Future>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        let requested = receiver_send_action(ReceiverSendObservation::Handle {
            pinned: self.handle.as_str(),
            requested: handle.as_str(),
        });
        if !matches!(requested, ReceiverSendAction::ReadPlacement) || !live(self.valid_until) {
            return None;
        }
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(self.valid_until) => None,
            output = with_acknowledged_sandbox_owner(handle, &self.acknowledgement, effect) => {
                Some(output)
            }
        }
    }
}

/// A confirmed receiver and the exact grant that authorized it.
struct ConfirmedGrant {
    receiver: ConfirmedSandboxReceiver,
    target: ReceiverTarget,
    write_fence: u64,
}

/// The committed operation can proceed with a receiver or a durable proof
/// that its cold Create allocation has yet to be dispatched.
pub(crate) enum SandboxOperationAuthority {
    Receiver(ConfirmedSandboxReceiver),
    UndispatchedCreate { valid_until: Instant },
}

pub(crate) struct DurableSandboxReceiverCustody {
    store: Arc<dyn ReceiverGrantStore>,
    receiver: Arc<dyn SandboxEpochReceiver>,
}

impl DurableSandboxReceiverCustody {
    // formal: no decision — Keep both ports. | Constructor | No value is read.
    pub(crate) fn new(
        store: Arc<dyn ReceiverGrantStore>,
        receiver: Arc<dyn SandboxEpochReceiver>,
    ) -> Self {
        Self { store, receiver }
    }

    // formal: blocked — Read the proof of an undispatched Create first, then confirm the receiver. | Async Store and transport | No choice here. A missing proof goes on to the receiver. Scope by cma_operation_runner::routing::takeover_scope_contains. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    pub(crate) async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if !scope_contains(scope, &ctx.sandbox_id) {
            return Ok(None);
        }
        let deadline = Instant::now() + CONFIRMATION_BUDGET;
        if let Some(valid_until) = self.undispatched_create(scope, ctx, deadline).await? {
            return Ok(Some(SandboxOperationAuthority::UndispatchedCreate {
                valid_until,
            }));
        }
        Ok(self
            .confirm(scope, CustodyRequest::Operation(ctx), deadline)
            .await?
            .map(|confirmed| SandboxOperationAuthority::Receiver(confirmed.receiver)))
    }

    /// A durable proof, valid until the returned instant, that the cold Create
    /// allocation of `ctx` has yet to be dispatched.
    // formal: blocked — Read the durable proof before the deadline, then sample the clock. | Async Store and Tokio clock | Decided by cma_operation_runner::receiver_custody_rules::unclaimed_allocation and cma_operation_runner::receiver::receiver_window_live. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
        deadline: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        if !unclaimed_allocation(takeover_target(&ctx.quiescence_target)) {
            return Ok(None);
        }
        let undispatched =
            tokio::time::timeout_at(deadline, self.store.undispatched_create(scope, ctx))
                .await
                .map_err(|_| custody_timeout())??;
        Ok(undispatched.filter(|until| live(*until)))
    }

    // formal: blocked — Read the grant, exchange the challenge, read the grant again, confirm, then read it once more. | Async Store, transport and Tokio clock | Decided by cma_operation_runner::receiver_custody_rules::confirmable_grant, cma_operation_runner::receiver_custody_rules::challenge_covered, cma_operation_runner::receiver::receiver_window_live, cma_operation_runner::receiver_claim_rules::earlier_deadline, layer3_adapter::owner_protocol::sandbox_receiver_offer, cma_operation_runner::receiver_custody_rules::pinned_challenge, cma_operation_runner::receiver_renewal::renewal_deadline and cma_operation_runner::receiver_custody_rules::same_owner. | agent_manager::takeover::tests::changed_allocation_or_readback_keeps_create_on_hold
    async fn confirm(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        deadline: Instant,
    ) -> Result<Option<ConfirmedGrant>, SandboxStoreError> {
        let sandbox_id = request.sandbox_id();
        if !scope_contains(scope, sandbox_id) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, reason = "sandbox_outside_scope", "Sandbox receiver custody confirmation skipped");
            return Ok(None);
        }
        let Some(grant) =
            tokio::time::timeout_at(deadline, self.store.committed_grant(scope, request))
                .await
                .map_err(|_| custody_timeout())??
        else {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, reason = "grant_not_reserved", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        };
        if !confirmable_grant(
            &grant.target.member,
            scope.member_instance_id,
            request.matches(&grant),
        ) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, grant_member = %grant.target.member, owner_epoch = grant.target.epoch, reason = "grant_mismatch", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let started = Instant::now();
        let startup_receiver = startup_covered(request.startup_eligible(), grant.until, started);
        let window = renewal::renewal_window(
            started,
            started,
            started,
            deadline,
            grant.until,
            SANDBOX_RECEIVER_LEASE_MS,
        );
        if !challenge_covered(
            layer3_adapter::hosted::has_prepared_revive_receiver(),
            window.is_some(),
        ) {
            return Ok(None);
        }
        if !receiver_window_live(grant.until.saturating_duration_since(started).as_nanos()) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "grant_already_expired", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let owner = grant.target.owner();
        let challenge = tokio::time::timeout_at(
            earlier(grant.until, deadline),
            self.receiver
                .challenge(&grant.target.handle, &owner, startup_receiver),
        )
        .await
        .map_err(|_| custody_timeout())??;
        let received = Instant::now();
        let Some(lease) = sandbox_receiver_offer(startup_receiver, challenge.valid_for_ms) else {
            return Ok(None);
        };
        let receiver_lease_ms = lease.millis();
        let receiver_window = |now, grant_until| {
            renewal::renewal_window(
                started,
                received,
                now,
                deadline,
                grant_until,
                receiver_lease_ms,
            )
        };
        if !matches!(
            pinned_challenge(
                true,
                owner_token(&owner),
                owner_token(&challenge.owner),
                &challenge.nonce,
                true,
            ),
            PinnedChallenge::Confirm
        ) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "challenge_invalid", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let Some(valid_until) = receiver_window(received, grant.until) else {
            tracing::warn!(
                %sandbox_id,
                member = scope.member_instance_id,
                owner_epoch = grant.target.epoch,
                grant_remaining_ms = grant.until.saturating_duration_since(received).as_millis() as u64,
                challenge_ms = received.saturating_duration_since(started).as_millis() as u64,
                receiver_lease_ms,
                reason = "challenge_window_refused",
                "Sandbox receiver custody confirmation deferred"
            );
            return Ok(None);
        };
        let confirmation = SandboxOwnerConfirmation {
            owner,
            nonce: challenge.nonce,
        };
        tokio::time::timeout_at(earlier(valid_until, deadline), async {
            let Some(proved_until) = self.store.confirm_grant(scope, request, &grant).await? else {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "pre_confirm_grant_missing", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            };
            if receiver_window(Instant::now(), proved_until).is_none() {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, proved_remaining_ms = proved_until.saturating_duration_since(received).as_millis() as u64, receiver_lease_ms, reason = "pre_confirm_window_refused", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            layer3_adapter::hosted::arm_prepared_revive_confirm(earlier(
                earlier(valid_until, deadline),
                proved_until,
            ));
            let acknowledgement = self
                .receiver
                .confirm(&grant.target.handle, &confirmation)
                .await?;
            if !same_owner(
                owner_token(&acknowledgement.owner),
                owner_token(&confirmation.owner),
            ) {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "acknowledgement_owner_mismatch", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            let Some(proved_until) = layer3_adapter::hosted::qualify_prepared_revive_receiver(
                &acknowledgement,
                self.store.confirm_grant(scope, request, &grant),
                |error| SandboxStoreError::Unavailable(error.to_string()),
            ).await? else {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "post_ack_grant_missing", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            };
            if receiver_window(Instant::now(), proved_until).is_none() {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "post_ack_deadline_exceeded", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            Ok(Some(ConfirmedGrant {
                receiver: ConfirmedSandboxReceiver {
                    handle: grant.target.handle.clone(),
                    acknowledgement,
                    valid_until,
                    lease,
                },
                write_fence: grant.write_fence,
                target: grant.target,
            }))
        })
        .await
        .map_err(|_| custody_timeout())?
    }
}

// formal: no decision — Resolve the bucket of the Sandbox. | Sandbox identity | The scope is judged by cma_operation_runner::routing::takeover_scope_contains.
fn scope_contains(scope: &WorkScope<'_>, id: &SandboxId) -> bool {
    takeover_scope_contains(scope, sandbox_shard_id(id.as_str()))
}

// formal: no decision — Name the passed deadline. | Store error | One constant answer.
fn custody_timeout() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Sandbox receiver custody deadline passed".into())
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for DurableSandboxReceiverCustody {
    // formal: blocked — Forward the exact operation. | Async trait | No choice here. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        committed: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        DurableSandboxReceiverCustody::confirm_operation(self, scope, committed).await
    }

    // formal: blocked — Forward the exact operation renewal. | Async trait | No choice here. | agent_manager::takeover::renewal::tests::pinned_startup_renewal_stops_before_challenge_when_grant_is_short
    async fn renew_operation_receiver(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew_operation(scope, claim, receiver, previous).await
    }

    // formal: blocked — Confirm the Active receiver and name its acknowledged runtime. | Async trait | No choice here. | agent_manager::takeover::tests::changed_allocation_or_readback_keeps_create_on_hold
    async fn confirm_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
    ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
        Ok(self
            .confirm(
                scope,
                CustodyRequest::Active {
                    sandbox,
                    observed_epoch,
                    purpose: ActiveReceiverPurpose::CredentialDelivery,
                },
                Instant::now() + CONFIRMATION_BUDGET,
            )
            .await?
            .map(|ConfirmedGrant { receiver, .. }| CredentialReceiverProof {
                runtime: receiver.acknowledgement.owner.runtime.clone(),
                owner_epoch: receiver.acknowledgement.owner.epoch,
                // The rotation must present this exact acknowledged owner.
                receiver,
            }))
    }
}

#[async_trait::async_trait]
impl WorkspaceReceiverCustody for DurableSandboxReceiverCustody {
    // formal: blocked — Forward the exact Sandbox. | Async trait | No choice here. | agent_manager::takeover::renewal::tests::pinned_startup_renewal_stops_before_challenge_when_grant_is_short
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        self.confirm_renewable_workspace(scope, sandbox).await
    }

    // formal: blocked — Forward the exact receiver. | Async trait | No choice here. | agent_manager::takeover::renewal::tests::pinned_startup_renewal_stops_before_challenge_when_grant_is_short
    async fn renew_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew(scope, receiver, previous).await
    }
}

// formal: no decision — Measure the remaining time of the grant. | Tokio clock | Decided by cma_operation_runner::receiver_custody_rules::carried_remaining and cma_sandbox_ops::revive_acquisition::startup_receiver_opt_in.
fn startup_covered(eligible: bool, until: Instant, now: Instant) -> bool {
    let remaining_ms = carried_remaining(until.saturating_duration_since(now).as_millis());
    startup_receiver_opt_in(eligible, remaining_ms)
}
