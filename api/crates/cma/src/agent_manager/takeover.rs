use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    fenced_timeout::{OperationContext, QuiescenceTarget},
    SandboxReceiverCustody, WorkspaceReceiverCustody,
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
    hosted::with_tracked_sandbox_owner,
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner,
    },
    RuntimeHandle,
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

mod mongo;
mod targets;
#[cfg(test)]
mod tests;
mod workspace;
#[cfg(test)]
pub(crate) use tests::home::native_home_with_bootstrap;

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

/// Acknowledgement of the owner installed on this exact runtime boot.
#[derive(Clone)]
pub(crate) struct ConfirmedSandboxReceiver {
    pub(crate) refused: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) handle: RuntimeHandle,
    pub(crate) acknowledgement: SandboxOwnerAcknowledgement,
}

impl ConfirmedSandboxReceiver {
    pub(crate) async fn send<F: Future>(
        &self,
        handle: &RuntimeHandle,
        effect: F,
    ) -> Option<F::Output> {
        if self.handle != *handle || self.refused.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        Some(
            with_tracked_sandbox_owner(handle, &self.acknowledgement, self.refused.clone(), effect)
                .await,
        )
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
    installed:
        moka::sync::Cache<SandboxId, Arc<tokio::sync::Mutex<Option<ConfirmedSandboxReceiver>>>>,
}

impl DurableSandboxReceiverCustody {
    pub(crate) fn new(
        store: Arc<dyn ReceiverGrantStore>,
        receiver: Arc<dyn SandboxEpochReceiver>,
    ) -> Self {
        Self {
            store,
            receiver,
            // Eviction only requires another confirmation of the same durable epoch.
            installed: moka::sync::Cache::new(4096),
        }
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
            .map(SandboxOperationAuthority::Receiver))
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
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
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
        if grant.target.member != scope.member_instance_id || !request.matches(&grant) {
            tracing::warn!(%sandbox_id, member = scope.member_instance_id, grant_member = %grant.target.member, owner_epoch = grant.target.epoch, reason = "grant_mismatch", "Sandbox receiver custody confirmation deferred");
            return Ok(None);
        }
        let slot = self
            .installed
            .get_with(sandbox_id.clone(), || Arc::default());
        tokio::time::timeout_at(deadline, async {
            let mut installed = slot.lock().await;
            if Instant::now() >= grant.until {
                return Ok(None);
            }
            installed.take_if(|known| known.refused.load(std::sync::atomic::Ordering::Acquire));
            let owner = grant.target.owner();
            if let Some(known) = installed.as_ref().filter(|known| {
                known.handle == grant.target.handle && known.acknowledgement.owner == owner
            }) {
                return Ok(Some(known.clone()));
            }
            let challenge = self
                .receiver
                .challenge(&grant.target.handle, &owner)
                .await?;
            if challenge.owner != owner
                || challenge.nonce.is_empty()
                || challenge.nonce_valid_for_ms
                    != layer3_adapter::owner_protocol::SANDBOX_OWNER_CHALLENGE_TTL_MS
            {
                return Ok(None);
            }
            let confirmation = SandboxOwnerConfirmation {
                owner,
                nonce: challenge.nonce,
            };
            if self
                .store
                .confirm_grant(scope, request, &grant)
                .await?
                .is_none()
            {
                return Ok(None);
            }
            let acknowledgement = self
                .receiver
                .confirm(&grant.target.handle, &confirmation)
                .await?;
            if acknowledgement.owner != confirmation.owner
                || self
                    .store
                    .confirm_grant(scope, request, &grant)
                    .await?
                    .is_none()
            {
                return Ok(None);
            }
            let receiver = ConfirmedSandboxReceiver {
                refused: Default::default(),
                handle: grant.target.handle,
                acknowledgement,
            };
            *installed = Some(receiver.clone());
            Ok(Some(receiver))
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
        sandbox.require_sandbox_epoch_receiver()?;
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
            .map(|receiver| CredentialReceiverProof {
                runtime: receiver.acknowledgement.owner.runtime.clone(),
                owner_epoch: receiver.acknowledgement.owner.epoch,
                // The rotation must present this exact acknowledged owner.
                receiver,
            }))
    }
}

#[async_trait::async_trait]
impl WorkspaceReceiverCustody for DurableSandboxReceiverCustody {
    async fn confirm_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        self.confirm_workspace(scope, sandbox).await
    }
}
