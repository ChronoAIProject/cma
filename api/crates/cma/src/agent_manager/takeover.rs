use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    fenced_timeout::{OperationContext, QuiescenceTarget},
    SandboxReceiverCustody, WorkspaceReceiverCustody,
};
use crate::store::ActiveReceiverPurpose;
use cma_operation_runner::receiver::{
    image_update_grant_generation_matches, operation_grant_route, receiver_challenge_admission,
    receiver_grant_matches, receiver_identity_evidence_matches, receiver_owner_echo_matches,
    receiver_readback_plan, receiver_send_action, receiver_window_live, undispatched_create_scope,
    ChallengeAdmission, OperationGrantRoute, ReceiverChallenge, ReceiverGrantCustody,
    ReceiverGrantObservation, ReceiverIdentityEvidence, ReceiverReadbackPlan, ReceiverSendAction,
    ReceiverSendObservation,
};
use cma_operation_runner::routing::takeover_scope_contains;
#[cfg(test)]
use layer2_core::agent_ownership::PROTOCOL_VERSION;
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{store::SandboxStoreError, Sandbox, SandboxStatus},
    sandbox_shard_id, SandboxId,
};
use layer3_adapter::{
    hosted::with_acknowledged_sandbox_owner,
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxOwnerToken, SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
    },
    RuntimeHandle,
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

#[path = "takeover/store_port.rs"]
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
    fn sandbox_id(&self) -> &SandboxId {
        match self {
            Self::Operation(ctx) => &ctx.sandbox_id,
            Self::Active { sandbox, .. } => &sandbox.id,
        }
    }

    // formal: core — Apply the verified route after grant custody and compare the exact returned and reconstructed target. | receiver::receiver_identity_evidence_matches
    fn matches(&self, scope: &WorkScope<'_>, grant: &ReceiverGrant) -> bool {
        let custody = match self {
            Self::Operation(ctx) => ReceiverGrantCustody::Operation {
                member: &ctx.lease.owner_member,
                epoch: ctx.owner_epoch,
                fence: ctx.lease.op_fence,
            },
            Self::Active { observed_epoch, .. } => ReceiverGrantCustody::Active {
                observed_epoch: *observed_epoch,
            },
        };
        if !receiver_grant_matches(
            self.sandbox_id().as_str(),
            scope.member_instance_id,
            custody,
            grant.observation(),
        ) {
            return false;
        }
        match self {
            Self::Operation(ctx) => match operation_grant_route(
                ctx.lease.op_kind,
                &ctx.quiescence_target,
                ctx.runtime_generation,
                grant.target.runtime.generation,
            ) {
                OperationGrantRoute::CheckReviveReplacement => {
                    ReceiverTarget::matches_revive_replacement(
                        ctx,
                        grant.target.handle.as_str(),
                        &grant.target.runtime.boot_id,
                        &grant.target.runtime.home_identity,
                    )
                }
                OperationGrantRoute::CheckRetainedReceiver => {
                    let Some(target) = ReceiverTarget::retained_operation(ctx) else {
                        return false;
                    };
                    receiver_identity_evidence_matches(
                        ReceiverIdentityEvidence::Target(target.identity()),
                        ReceiverIdentityEvidence::Target(grant.target.identity()),
                    )
                }
                OperationGrantRoute::CheckImageGeneration => {
                    image_update_grant_generation_matches(
                        ctx.lease.phase,
                        ctx.runtime_generation,
                        grant.target.runtime.generation,
                    )
                }
                OperationGrantRoute::Admit => true,
                OperationGrantRoute::Refuse => false,
            },
            Self::Active { sandbox, .. } => {
                let Some(target) =
                    ReceiverTarget::active(sandbox, &grant.target.member, grant.target.epoch)
                else {
                    return false;
                };
                receiver_identity_evidence_matches(
                    ReceiverIdentityEvidence::Target(target.identity()),
                    ReceiverIdentityEvidence::Target(grant.target.identity()),
                )
            }
        }
    }
}

pub(crate) struct ReceiverGrant {
    pub(crate) target: ReceiverTarget,
    pub(crate) write_fence: u64,
    pub(crate) until: Instant,
}

impl ReceiverGrant {
    // formal: no decision — Borrow the exact grant coordinates and the independently returned runtime handle.
    fn identity(&self) -> ReceiverIdentityEvidence<'_> {
        ReceiverIdentityEvidence::Grant {
            target: self.target.identity(),
            write_fence: self.write_fence,
        }
    }

    // formal: no decision — Borrow the recorded runtime, member, epoch and fence fields.
    fn observation(&self) -> ReceiverGrantObservation<'_> {
        ReceiverGrantObservation {
            sandbox: &self.target.runtime.sandbox_id,
            member: &self.target.member,
            epoch: self.target.epoch,
            fence: self.write_fence,
            generation: self.target.runtime.generation,
            boot: &self.target.runtime.boot_id,
            home: &self.target.runtime.home_identity,
        }
    }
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
}

impl ConfirmedSandboxReceiver {
    /// Send `effect` on this exact receiver as its acknowledged owner, bounded
    /// by the receiver lease as the Sandbox sender bounds its sends. Nothing is
    /// sent once the lease has passed, and an effect still pending at
    /// `valid_until`, binding and endpoint lookup included, is abandoned.
    // formal: core — Check the exact handle before sampling the lease and keep the deadline-first send. | receiver::receiver_send_action
    pub(crate) async fn send<F: Future>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        if receiver_send_action(ReceiverSendObservation::Handle {
            pinned: self.handle.as_str(),
            requested: handle.as_str(),
        }) != ReceiverSendAction::ReadPlacement
            || !receiver_window_live(
                self.valid_until
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            )
        {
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
    // formal: core — Offer only an unbound allocation to the Store, then sample the returned deadline. | receiver::undispatched_create_scope
    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
        deadline: Instant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        if !undispatched_create_scope(None, &ctx.quiescence_target) {
            return Ok(None);
        }
        let undispatched =
            tokio::time::timeout_at(deadline, self.store.undispatched_create(scope, ctx))
                .await
                .map_err(|_| custody_timeout())??;
        Ok(undispatched.filter(|until| {
            receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
        }))
    }

    // formal: core — Pass the wire owners and sampled Instant spans to receiver_challenge_admission and check the acknowledgement before the second readback. | receiver::receiver_challenge_admission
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
        if !request.matches(scope, &grant) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, grant_member = %grant.target.member, owner_epoch = grant.target.epoch, reason = "grant_mismatch", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let started = Instant::now();
        if !receiver_window_live(grant.until.saturating_duration_since(started).as_nanos()) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "grant_already_expired", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let owner = grant.target.owner();
        let challenge = tokio::time::timeout_at(
            grant.until.min(deadline),
            self.receiver.challenge(&grant.target.handle, &owner),
        )
        .await
        .map_err(|_| custody_timeout())??;
        let received = Instant::now();
        let lifetime = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
        let valid_until = started + lifetime;
        let expires_by = received + lifetime;
        match receiver_challenge_admission(ReceiverChallenge {
            requested_owner: owner_token(&owner),
            echoed_owner: owner_token(&challenge.owner),
            nonce: &challenge.nonce,
            advertised_lease_ms: challenge.valid_for_ms,
            required_lease_ms: SANDBOX_RECEIVER_LEASE_MS,
            local_remaining_ns: Some(valid_until.saturating_duration_since(received).as_nanos()),
            grant_headroom_ns: grant.until.saturating_duration_since(expires_by).as_nanos(),
        }) {
            ChallengeAdmission::InvalidChallenge => {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "challenge_invalid", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            ChallengeAdmission::GrantTooShort => {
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
            ChallengeAdmission::Admit => {}
        }
        let confirmation = SandboxOwnerConfirmation {
            owner,
            nonce: challenge.nonce,
        };
        tokio::time::timeout_at(valid_until.min(deadline), async {
            match readback_plan(self.store.confirm_grant(scope, request, &grant).await?, expires_by, || None) {
                ReceiverReadbackPlan::Missing => {
                    tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "pre_confirm_grant_missing", "Sandbox receiver custody confirmation deferred");
                    return Ok(None);
                }
                ReceiverReadbackPlan::Refuse(proved_until) => {
                    tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, proved_remaining_ms = proved_until.saturating_duration_since(received).as_millis() as u64, receiver_lease_ms = SANDBOX_RECEIVER_LEASE_MS, reason = "pre_confirm_grant_shorter_than_lease", "Sandbox receiver custody confirmation deferred");
                    return Ok(None);
                }
                ReceiverReadbackPlan::Grant(_) => {}
            }
            let acknowledgement = self
                .receiver
                .confirm(&grant.target.handle, &confirmation)
                .await?;
            if !receiver_owner_echo_matches(owner_token(&confirmation.owner), owner_token(&acknowledgement.owner)) {
                tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "acknowledgement_owner_mismatch", "Sandbox receiver custody confirmation deferred");
                return Ok(None);
            }
            match readback_plan(
                self.store.confirm_grant(scope, request, &grant).await?,
                expires_by,
                || Some(valid_until.saturating_duration_since(Instant::now()).as_nanos()),
            ) {
                ReceiverReadbackPlan::Missing => {
                    tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "post_ack_grant_missing", "Sandbox receiver custody confirmation deferred");
                    return Ok(None);
                }
                ReceiverReadbackPlan::Refuse(_) => {
                    tracing::warn!(%sandbox_id, member = scope.member_instance_id, owner_epoch = grant.target.epoch, reason = "post_ack_deadline_exceeded", "Sandbox receiver custody confirmation deferred");
                    return Ok(None);
                }
                ReceiverReadbackPlan::Grant(_) => {}
            }
            Ok(Some(ConfirmedGrant {
                receiver: ConfirmedSandboxReceiver {
                    handle: grant.target.handle.clone(),
                    acknowledgement,
                    valid_until,
                },
                write_fence: grant.write_fence,
                target: grant.target,
            }))
        })
        .await
        .map_err(|_| custody_timeout())?
    }
}

// formal: no decision — Borrow the wire protocol, holder and runtime coordinates without changing them.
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

// formal: core — Project the observed clock spans into the receiver readback rule. | receiver::receiver_readback_plan
fn readback_plan(
    deadline: Option<Instant>,
    expires_by: Instant,
    local_remaining: impl FnOnce() -> Option<u128>,
) -> ReceiverReadbackPlan<Instant> {
    match deadline {
        Some(until) => {
            let local_remaining = local_remaining();
            let grant_remaining = until.saturating_duration_since(expires_by).as_nanos();
            receiver_readback_plan(Some((until, grant_remaining)), local_remaining)
        }
        None => receiver_readback_plan(None, None),
    }
}

// formal: core — Resolve the canonical Sandbox shard, then apply the receiver routing contract. | routing::takeover_scope_contains
fn scope_contains(scope: &WorkScope<'_>, id: &SandboxId) -> bool {
    takeover_scope_contains(scope, sandbox_shard_id(id.as_str()))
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
