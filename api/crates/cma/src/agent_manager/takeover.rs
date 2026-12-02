use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof,
    execution::persisted_sandbox_status,
    fenced_timeout::{Confirmed, OperationContext, OperationResource, QuiescenceTarget},
    SandboxReceiverCustody,
};
use crate::store::MongoSandboxStore;
use layer2_core::{
    agent_ownership::{WorkScope, PROTOCOL_VERSION},
    sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError, Sandbox, SandboxStatus},
    sandbox_shard_id, SandboxId,
};
use layer3_adapter::{
    owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
        SandboxTransportOwner, OWNER_PROTOCOL_VERSION, SANDBOX_RECEIVER_LEASE_MS,
    },
    wire::v4::RuntimeIdentity,
    RuntimeHandle,
};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

const CONFIRMATION_BUDGET: Duration = Duration::from_millis(1_500);

/// The existing Sandbox phase store owns the committed claim and its fence.
pub(crate) struct MongoOperationGrant {
    pub(crate) store: Arc<MongoSandboxStore>,
    pub(crate) routing: DispatchRouting,
}

impl MongoOperationGrant {
    async fn observe(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some(target) = ReceiverTarget::retained_operation(ctx) else {
            return Ok(None);
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        if ctx.owner_epoch == 0
            || ctx.lease.owner_member != scope.member_instance_id
            || self.placement_deadline(scope, shard).is_none()
        {
            return Ok(None);
        }
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(ctx.lease.op_kind)?.as_str());
        let observed_at = Instant::now();
        let store_now = phases.server_time_ms().await?;
        let expiry = ctx.lease.lease_until_ms.saturating_sub(store_now);
        if expiry <= 0
            || self
                .store
                .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
                .await?
                .as_ref()
                != Some(ctx)
            || !matches!(
                phases.confirm_claim(ctx).await?,
                Confirmed::Applied(()) | Confirmed::Replayed(())
            )
        {
            return Ok(None);
        }
        let Some(placement_until) = self.placement_deadline(scope, shard) else {
            return Ok(None);
        };
        let until =
            observed_at + Duration::from_millis(expiry as u64).min(ActiveOpLease::LEASE_DURATION);
        let until = until.min(placement_until);
        Ok((Instant::now() < until).then_some(ReceiverGrant {
            target,
            write_fence: ctx.lease.op_fence,
            until,
        }))
    }

    async fn reserve_active(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let shard = sandbox_shard_id(sandbox.id.as_str());
        if ReceiverTarget::active(sandbox, scope.member_instance_id, observed_epoch).is_none()
            || self.placement_deadline(scope, shard).is_none()
        {
            return Ok(None);
        }
        let started = Instant::now();
        let Some(committed) = self
            .store
            .reserve_active_credential_receiver(scope, sandbox, observed_epoch)
            .await?
        else {
            return Ok(None);
        };
        Ok(self
            .active_deadline(
                scope,
                shard,
                started,
                committed.server_now_ms,
                committed.expires_at_ms,
            )
            .and_then(|until| {
                Some(ReceiverGrant {
                    target: ReceiverTarget::active(
                        sandbox,
                        scope.member_instance_id,
                        committed.owner_epoch,
                    )?,
                    write_fence: committed.write_fence,
                    until,
                })
            }))
    }

    fn active_deadline(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        started: Instant,
        server_now_ms: i64,
        expires_at_ms: i64,
    ) -> Option<Instant> {
        let remaining_ms = u64::try_from(expires_at_ms.checked_sub(server_now_ms)?).ok()?;
        let database_until = started.checked_add(Duration::from_millis(remaining_ms))?;
        let until = database_until.min(self.placement_deadline(scope, shard)?);
        (Instant::now() < until).then_some(until)
    }

    fn placement_deadline(&self, scope: &WorkScope<'_>, shard: u16) -> Option<Instant> {
        let view = self.routing.snapshot(Instant::now())?;
        let current = view.work_scope()?;
        (current.member_instance_id == scope.member_instance_id
            && current.protocol == scope.protocol
            && current.placement_revision == scope.placement_revision
            && current.buckets.binary_search(&shard).is_ok())
        .then(|| view.valid_until())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CustodyRequest<'a> {
    Operation(&'a OperationContext),
    Active {
        sandbox: &'a Sandbox,
        observed_epoch: u64,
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
            Self::Operation(ctx) => ReceiverTarget::retained_operation(ctx).is_some_and(|target| {
                target == grant.target && grant.write_fence == ctx.lease.op_fence
            }),
            Self::Active {
                sandbox,
                observed_epoch,
            } => {
                grant.write_fence > 0
                    && grant.target.epoch >= *observed_epoch
                    && ReceiverTarget::active(sandbox, &grant.target.member, grant.target.epoch)
                        .is_some_and(|target| target == grant.target)
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReceiverTarget {
    pub(crate) handle: RuntimeHandle,
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) member: String,
    pub(crate) epoch: u64,
}

impl ReceiverTarget {
    fn active(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        if sandbox.status != SandboxStatus::Active {
            return None;
        }
        let binding = sandbox.runtime.as_ref()?;
        let generation = binding
            .provision_generation
            .filter(|generation| *generation > 0)?;
        let boot_id = binding
            .boot_id
            .as_ref()
            .filter(|boot_id| !boot_id.is_empty())?;
        if binding.runtime_id.is_empty() {
            return None;
        }
        let home_identity = sandbox
            .lifecycle
            .home
            .as_ref()?
            .attachment()?
            .identity()
            .ok()?;
        Some(Self {
            handle: RuntimeHandle::new(&binding.runtime_id),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
                generation,
                boot_id: boot_id.clone(),
                home_identity,
            },
            member: member.into(),
            epoch,
        })
    }

    fn owner(&self) -> SandboxTransportOwner {
        SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: self.runtime.clone(),
            instance_id: self.member.clone(),
            epoch: self.epoch,
        }
    }

    fn retained_operation(ctx: &OperationContext) -> Option<Self> {
        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &ctx.quiescence_target
        else {
            return None;
        };
        (ctx.resource == OperationResource::Sandbox && !runtime_id.is_empty()).then(|| Self {
            handle: RuntimeHandle(runtime_id.clone()),
            runtime: RuntimeIdentity {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                boot_id: boot_id.clone(),
                home_identity: home_identity.clone(),
            },
            member: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        })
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
impl ReceiverGrantStore for MongoOperationGrant {
    async fn committed_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        match request {
            CustodyRequest::Operation(ctx) => self.observe(scope, ctx).await,
            CustodyRequest::Active {
                sandbox,
                observed_epoch,
            } => self.reserve_active(scope, sandbox, observed_epoch).await,
        }
    }

    async fn confirm_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        match request {
            CustodyRequest::Operation(ctx) => Ok(self
                .observe(scope, ctx)
                .await?
                .filter(|current| {
                    current.target == grant.target && current.write_fence == grant.write_fence
                })
                .map(|current| current.until)),
            CustodyRequest::Active { sandbox, .. } => {
                let shard = sandbox_shard_id(sandbox.id.as_str());
                if self.placement_deadline(scope, shard).is_none() {
                    return Ok(None);
                }
                let started = Instant::now();
                let Some(current) = self
                    .store
                    .read_active_credential_receiver(scope, sandbox, grant.target.epoch)
                    .await?
                else {
                    return Ok(None);
                };
                if current.owner_epoch != grant.target.epoch
                    || current.write_fence != grant.write_fence
                {
                    return Ok(None);
                }
                Ok(self.active_deadline(
                    scope,
                    shard,
                    started,
                    current.server_now_ms,
                    current.expires_at_ms,
                ))
            }
        }
    }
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

    async fn confirm(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
    ) -> Result<Option<ReceiverTarget>, SandboxStoreError> {
        let id = request.sandbox_id();
        if scope.protocol != PROTOCOL_VERSION
            || scope.member_instance_id.is_empty()
            || scope
                .buckets
                .binary_search(&sandbox_shard_id(id.as_str()))
                .is_err()
        {
            return Ok(None);
        }
        let deadline = Instant::now() + CONFIRMATION_BUDGET;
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
            Ok((Instant::now() < valid_until && expires_by < proved_until).then_some(grant.target))
        })
        .await
        .map_err(|_| custody_timeout())?
    }
}

fn custody_timeout() -> SandboxStoreError {
    SandboxStoreError::Unavailable("Sandbox receiver custody deadline passed".into())
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for DurableSandboxReceiverCustody {
    async fn confirm_epoch(
        &self,
        scope: &WorkScope<'_>,
        committed: &OperationContext,
    ) -> Result<Option<u64>, SandboxStoreError> {
        Ok(self
            .confirm(scope, CustodyRequest::Operation(committed))
            .await?
            .map(|target| target.epoch))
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
                },
            )
            .await?
            .map(|target| CredentialReceiverProof {
                runtime: target.runtime,
                owner_epoch: target.epoch,
            }))
    }
}
