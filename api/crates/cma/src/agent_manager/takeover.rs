use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    fenced_timeout::{OperationContext, QuiescenceTarget},
    SandboxReceiverCustody,
};
use crate::store::ActiveReceiverPurpose;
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
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner, SANDBOX_RECEIVER_LEASE_MS,
    },
    RuntimeHandle,
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

mod mongo;
mod targets;
#[cfg(test)]
mod tests;

pub(crate) use mongo::MongoOperationGrant;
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
    async fn active_receiver_epoch(&self, _sandbox: &Sandbox) -> Result<u64, SandboxStoreError> {
        Ok(0)
    }

    /// The Sandbox's admitted, executing major operation, read with majority.
    async fn admitted_operation(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(None)
    }

    /// Use a fresh durable read of the exact grant, lease, parent binding and
    /// member. Return the conservative local deadline of that observation.
    async fn confirm_grant(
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
        if matches!(
            ctx.quiescence_target,
            QuiescenceTarget::Allocation {
                claim: None,
                controller: None,
                ..
            }
        ) {
            let undispatched =
                tokio::time::timeout_at(deadline, self.store.undispatched_create(scope, ctx))
                    .await
                    .map_err(|_| custody_timeout())??;
            if let Some(valid_until) = undispatched.filter(|until| Instant::now() < *until) {
                return Ok(Some(SandboxOperationAuthority::UndispatchedCreate {
                    valid_until,
                }));
            }
        }
        Ok(self
            .confirm(scope, CustodyRequest::Operation(ctx), deadline)
            .await?
            .map(SandboxOperationAuthority::Receiver))
    }

    async fn confirm(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        deadline: Instant,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        if !scope_contains(scope, request.sandbox_id()) {
            return Ok(None);
        }
        let Some(grant) =
            tokio::time::timeout_at(deadline, self.store.committed_grant(scope, request))
                .await
                .map_err(|_| custody_timeout())??
        else {
            return Ok(None);
        };
        if grant.target.member != scope.member_instance_id || !request.matches(&grant) {
            return Ok(None);
        }
        let started = Instant::now();
        if started >= grant.until {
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
        if challenge.owner != owner
            || challenge.nonce.is_empty()
            || challenge.valid_for_ms != SANDBOX_RECEIVER_LEASE_MS
            || expires_by >= grant.until
            || received >= valid_until
        {
            return Ok(None);
        }
        let confirmation = SandboxOwnerConfirmation {
            owner,
            nonce: challenge.nonce,
        };
        tokio::time::timeout_at(valid_until.min(deadline), async {
            let Some(proved_until) = self.store.confirm_grant(scope, request, &grant).await? else {
                return Ok(None);
            };
            if expires_by >= proved_until {
                return Ok(None);
            }
            let acknowledgement = self
                .receiver
                .confirm(&grant.target.handle, &confirmation)
                .await?;
            if acknowledgement.owner != confirmation.owner {
                return Ok(None);
            }
            let Some(proved_until) = self.store.confirm_grant(scope, request, &grant).await? else {
                return Ok(None);
            };
            Ok(
                (Instant::now() < valid_until && expires_by < proved_until).then_some(
                    ConfirmedSandboxReceiver {
                        handle: grant.target.handle,
                        acknowledgement,
                        valid_until,
                    },
                ),
            )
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
            .map(|confirmed| CredentialReceiverProof {
                runtime: confirmed.acknowledgement.owner.runtime.clone(),
                owner_epoch: confirmed.acknowledgement.owner.epoch,
                // The rotation must present this exact acknowledged owner.
                receiver: confirmed,
            }))
    }

    async fn confirm_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        let deadline = Instant::now() + CONFIRMATION_BUDGET;
        match sandbox.status {
            SandboxStatus::Active => {
                let observed_epoch =
                    tokio::time::timeout_at(deadline, self.store.active_receiver_epoch(sandbox))
                        .await
                        .map_err(|_| custody_timeout())??;
                self.confirm(
                    scope,
                    CustodyRequest::Active {
                        sandbox,
                        observed_epoch,
                        purpose: ActiveReceiverPurpose::Workspace,
                    },
                    deadline,
                )
                .await
            }
            // A profile Workspace bootstraps while its Create operation still
            // owns the runtime; that operation's receiver is the acknowledged
            // Sandbox owner.
            SandboxStatus::Provisioning => {
                // Only the executing Create operation pinned on this parent: a
                // successor, rollback or other operation never lends its owner.
                let Some(pinned) = sandbox.operation_lease().filter(|lease| {
                    matches!(
                        lease.op_kind,
                        MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
                    ) && lease.phase == OpExecPhase::Executing
                }) else {
                    return Ok(None);
                };
                let Some(ctx) =
                    tokio::time::timeout_at(deadline, self.store.admitted_operation(sandbox))
                        .await
                        .map_err(|_| custody_timeout())??
                        .filter(|ctx| {
                            ctx.sandbox_id == sandbox.id
                                && ctx.lease.op_id == pinned.op_id
                                && ctx.lease.op_kind == pinned.op_kind
                                && ctx.lease.op_fence == pinned.op_fence
                                && ctx.lease.phase == pinned.phase
                                && ctx.lease.owner_member == pinned.owner_member
                        })
                else {
                    return Ok(None);
                };
                Ok(
                    match DurableSandboxReceiverCustody::confirm_operation(self, scope, &ctx)
                        .await?
                    {
                        Some(SandboxOperationAuthority::Receiver(confirmed)) => Some(confirmed),
                        Some(SandboxOperationAuthority::UndispatchedCreate { .. }) | None => None,
                    },
                )
            }
            _ => Ok(None),
        }
    }
}
