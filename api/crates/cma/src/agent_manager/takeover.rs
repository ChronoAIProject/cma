use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget},
    SandboxReceiverCustody, WorkspaceReceiverCustody,
};
use crate::store::ActiveReceiverPurpose;
use cma_sandbox_ops::revive_acquisition::{startup_receiver_operation, startup_receiver_opt_in};
use layer2_core::{
    agent_ownership::{WorkScope, PROTOCOL_VERSION},
    sandbox::{
        lifecycle::{MajorOpKind, OpExecPhase},
        store::SandboxStoreError,
        Sandbox, SandboxStatus,
    },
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
mod targets;
#[cfg(test)]
mod tests;

pub(crate) use mongo::MongoOperationGrant;
pub(crate) use renewal::RenewableSandboxReceiver;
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
    // formal: blocked — Project the actual operation's resource, phase and kind into the startup receiver rule. | startup_receiver_operation
    fn startup_eligible(self) -> bool {
        let Self::Operation(ctx) = self else {
            return false;
        };
        startup_receiver_operation(
            ctx.resource == OperationResource::Sandbox,
            ctx.lease.phase == OpExecPhase::Executing,
            matches!(
                ctx.lease.op_kind,
                MajorOpKind::ProvisionSandbox
                    | MajorOpKind::ClaimPreparedSandbox
                    | MajorOpKind::ReviveSandbox
            ),
        )
    }

    fn sandbox_id(&self) -> &SandboxId {
        match self {
            Self::Operation(ctx) => &ctx.sandbox_id,
            Self::Active { sandbox, .. } => &sandbox.id,
        }
    }

    fn matches(&self, grant: &ReceiverGrant) -> bool {
        if grant.target.runtime.sandbox_id != self.sandbox_id().as_str()
            || grant.target.epoch == 0
            || grant.target.runtime.generation == 0
            || grant.target.runtime.boot_id.is_empty()
            || grant.target.runtime.home_identity.is_empty()
        {
            return false;
        }
        match self {
            Self::Operation(ctx) => {
                grant.write_fence == ctx.lease.op_fence
                    && grant.target.member == ctx.lease.owner_member
                    && grant.target.epoch == ctx.owner_epoch
                    && match &ctx.quiescence_target {
                        QuiescenceTarget::RetainedRuntime { .. }
                            if ctx.lease.op_kind == MajorOpKind::ReviveSandbox =>
                        {
                            grant.target.runtime.generation == ctx.runtime_generation
                                && ReceiverTarget::matches_revive_replacement(
                                    ctx,
                                    grant.target.handle.as_str(),
                                    &grant.target.runtime.boot_id,
                                    &grant.target.runtime.home_identity,
                                )
                        }
                        QuiescenceTarget::RetainedRuntime { .. } => {
                            ReceiverTarget::retained_operation(ctx).as_ref() == Some(&grant.target)
                        }
                        QuiescenceTarget::Allocation { .. }
                            if ctx.lease.op_kind == MajorOpKind::UpdateSandboxImage =>
                        {
                            let generation = grant.target.runtime.generation;
                            generation < ctx.runtime_generation
                                || match ctx.lease.phase {
                                    OpExecPhase::Executing => generation == ctx.runtime_generation,
                                    OpExecPhase::FencingRollback => {
                                        Some(generation) == ctx.runtime_generation.checked_add(1)
                                    }
                                }
                        }
                        QuiescenceTarget::Allocation { .. } => {
                            grant.target.runtime.generation == ctx.runtime_generation
                        }
                        QuiescenceTarget::AgentSlot { .. } => false,
                    }
            }
            Self::Active {
                sandbox,
                observed_epoch,
                ..
            } => {
                grant.write_fence > 0
                    && grant.target.epoch >= *observed_epoch
                    && ReceiverTarget::active(sandbox, &grant.target.member, grant.target.epoch)
                        .is_some_and(|target| target == grant.target)
            }
        }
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

    /// Refresh the held operation and placement before a startup challenge.
    async fn refresh_startup_grant(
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
    pub(crate) async fn send<F: Future>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        if self.handle != *handle || Instant::now() >= self.valid_until {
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
    pub(crate) fn new(
        store: Arc<dyn ReceiverGrantStore>,
        receiver: Arc<dyn SandboxEpochReceiver>,
    ) -> Self {
        Self { store, receiver }
    }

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
    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
        deadline: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        if !matches!(
            ctx.quiescence_target,
            QuiescenceTarget::Allocation {
                claim: None,
                controller: None,
                ..
            }
        ) {
            return Ok(None);
        }
        let undispatched =
            tokio::time::timeout_at(deadline, self.store.undispatched_create(scope, ctx))
                .await
                .map_err(|_| custody_timeout())??;
        Ok(undispatched.filter(|until| Instant::now() < *until))
    }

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
        let Some(mut grant) =
            tokio::time::timeout_at(deadline, self.store.committed_grant(scope, request))
                .await
                .map_err(|_| custody_timeout())??
        else {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, reason = "grant_not_reserved", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        };
        if grant.target.member != scope.member_instance_id || !request.matches(&grant) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, grant_member = %grant.target.member, owner_epoch = grant.target.epoch, reason = "grant_mismatch", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let eligible = request.startup_eligible();
        if eligible && !startup_covered(eligible, grant.until, Instant::now()) {
            let Some(until) = tokio::time::timeout_at(
                deadline,
                self.store.refresh_startup_grant(scope, request, &grant),
            )
            .await
            .map_err(|_| custody_timeout())??
            else {
                return Ok(None);
            };
            grant.until = until;
        }
        let started = Instant::now();
        let startup_receiver = startup_covered(eligible, grant.until, started);
        let prepared = layer3_adapter::hosted::has_prepared_revive_receiver();
        if prepared
            && renewal::renewal_window(
                started,
                started,
                started,
                deadline,
                grant.until,
                SANDBOX_RECEIVER_LEASE_MS,
            )
            .is_none()
        {
            return Ok(None);
        }
        if started >= grant.until {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "grant_already_expired", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let owner = grant.target.owner();
        let challenge = tokio::time::timeout_at(
            grant.until.min(deadline),
            self.receiver
                .challenge(&grant.target.handle, &owner, startup_receiver),
        )
        .await
        .map_err(|_| custody_timeout())??;
        let received = Instant::now();
        let Some(lease) = sandbox_receiver_offer(startup_receiver, challenge.valid_for_ms) else {
            return Ok(None);
        };
        let lifetime = Duration::from_millis(lease.millis());
        let valid_until = started + lifetime;
        let expires_by = received + lifetime;
        let advertised_ms = challenge.valid_for_ms;
        let prepared_window = |now, grant_until| {
            renewal::renewal_window(started, received, now, deadline, grant_until, advertised_ms)
                .is_some()
        };
        if challenge.owner != owner || challenge.nonce.is_empty() || received >= valid_until {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "challenge_invalid", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        if (prepared && !prepared_window(received, grant.until))
            || (!prepared && expires_by >= grant.until)
        {
            tracing::warn!(
                %sandbox_id,
                member = scope.member_instance_id,
                owner_epoch = grant.target.epoch,
                grant_remaining_ms = grant.until.saturating_duration_since(received).as_millis() as u64,
                challenge_ms = received.saturating_duration_since(started).as_millis() as u64,
                receiver_lease_ms = SANDBOX_RECEIVER_LEASE_MS,
                reason = "grant_shorter_than_receiver_lease",
                "Sandbox receiver custody confirmation deferred"
            );
            return Ok(None);
        }
        let confirmation = SandboxOwnerConfirmation {
            owner,
            nonce: challenge.nonce,
        };
        tokio::time::timeout_at(valid_until.min(deadline), async {
            let Some(proved_until) = self.store.confirm_grant(scope, request, &grant).await? else {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "pre_confirm_grant_missing", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            };
            if (prepared && !prepared_window(Instant::now(), proved_until))
                || (!prepared && expires_by >= proved_until)
            {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, proved_remaining_ms = proved_until.saturating_duration_since(received).as_millis() as u64, receiver_lease_ms = SANDBOX_RECEIVER_LEASE_MS, reason = "pre_confirm_grant_shorter_than_lease", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            layer3_adapter::hosted::arm_prepared_revive_confirm(
                valid_until.min(deadline).min(proved_until),
            );
            let acknowledgement = self
                .receiver
                .confirm(&grant.target.handle, &confirmation)
                .await?;
            if acknowledgement.owner != confirmation.owner {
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
            let completed = Instant::now();
            if (prepared && !prepared_window(completed, proved_until))
                || (!prepared && (completed >= valid_until || expires_by >= proved_until))
            {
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

fn scope_contains(scope: &WorkScope<'_>, id: &SandboxId) -> bool {
    scope.protocol == PROTOCOL_VERSION
        && !scope.member_instance_id.is_empty()
        && scope
            .buckets
            .binary_search(&sandbox_shard_id(id.as_str()))
            .is_ok()
}

fn custody_timeout() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Sandbox receiver custody deadline passed".into())
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for DurableSandboxReceiverCustody {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        committed: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        DurableSandboxReceiverCustody::confirm_operation(self, scope, committed).await
    }

    // formal: blocked — Async trait forwards the exact operation renewal to shared custody. | receiver_renewal::renewal_deadline
    async fn renew_operation_receiver(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew_operation(scope, claim, receiver, previous).await
    }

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
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        self.confirm_renewable_workspace(scope, sandbox).await
    }

    async fn renew_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableSandboxReceiver,
        previous: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        self.renew(scope, receiver, previous).await
    }
}

// formal: blocked — Convert a monotonic grant sample into the proved startup opt-in input. | startup_receiver_opt_in
fn startup_covered(eligible: bool, until: Instant, now: Instant) -> bool {
    let remaining_ms =
        u64::try_from(until.saturating_duration_since(now).as_millis()).unwrap_or(u64::MAX);
    startup_receiver_opt_in(eligible, remaining_ms)
}
