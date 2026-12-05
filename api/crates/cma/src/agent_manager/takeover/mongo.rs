use super::{CustodyRequest, ReceiverGrant, ReceiverGrantStore, ReceiverTarget};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{Confirmed, OperationContext, OperationResource, QuiescenceTarget},
};
use crate::store::{ActiveReceiverPurpose, ImageUpdateEffect, MongoSandboxStore};
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{SandboxStore, SandboxStoreError},
        Sandbox,
    },
    sandbox_shard_id,
};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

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
        let Some(until) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let target = match (&ctx.quiescence_target, ctx.lease.op_kind, ctx.lease.phase) {
            (_, MajorOpKind::ReviveSandbox, _) => self.observe_revive(ctx).await?,
            (QuiescenceTarget::RetainedRuntime { .. }, _, _) => {
                ReceiverTarget::retained_operation(ctx)
            }
            (
                QuiescenceTarget::Allocation {
                    claim: None,
                    controller: None,
                    ..
                },
                MajorOpKind::ProvisionSandbox,
                _,
            ) => self.observe_cold_create(ctx).await?,
            (
                QuiescenceTarget::Allocation { .. },
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox,
                OpExecPhase::Executing,
            ) => self
                .store
                .read_executing_create(ctx)
                .await?
                .and_then(|parent| ReceiverTarget::allocated_operation(ctx, &parent)),
            (
                QuiescenceTarget::Allocation { .. },
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox,
                OpExecPhase::FencingRollback,
            ) => self
                .store
                .read_rollback_create(ctx)
                .await?
                .and_then(|(parent, _)| ReceiverTarget::allocated_operation(ctx, &parent)),
            (QuiescenceTarget::Allocation { .. }, MajorOpKind::UpdateSandboxImage, _) => {
                return self.observe_image_update(scope, ctx, until).await;
            }
            _ => None,
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        Ok(target.and_then(|target| {
            let until = until.min(self.placement_deadline(scope, shard)?);
            (Instant::now() < until).then_some(ReceiverGrant {
                target,
                write_fence: ctx.lease.op_fence,
                until,
            })
        }))
    }

    async fn observe_cold_create(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverTarget>, SandboxStoreError> {
        let native = match ctx.lease.phase {
            OpExecPhase::Executing => self.store.read_executing_cold_create_receiver(ctx).await?,
            OpExecPhase::FencingRollback => self.store.read_cold_create_receiver(ctx).await?,
        };
        if let Some(parent) = native {
            return Ok(ReceiverTarget::cold_native_create(ctx, &parent));
        }
        let parent = match ctx.lease.phase {
            OpExecPhase::Executing => self.store.read_executing_create(ctx).await?,
            OpExecPhase::FencingRollback => self
                .store
                .read_rollback_create(ctx)
                .await?
                .map(|(parent, _)| parent),
        };
        Ok(parent.and_then(|parent| ReceiverTarget::allocated_operation(ctx, &parent)))
    }

    async fn observe_revive(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverTarget>, SandboxStoreError> {
        if let Some(dispatch) = self.store.read_revive_receiver_dispatch(ctx).await? {
            let handle = layer3_adapter::RuntimeHandle::new(&dispatch.runtime_id);
            let runtime = layer3_adapter::wire::v4::RuntimeIdentity {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                boot_id: dispatch.boot_id.clone(),
                home_identity: dispatch.home_identity.clone(),
            };
            if !self
                .store
                .bound_receiver_matches(ctx, &handle, &runtime)
                .await?
            {
                return Ok(None);
            }
            return Ok(ReceiverTarget::revive_replacement(
                ctx,
                dispatch.runtime_id,
                dispatch.boot_id,
                dispatch.home_identity,
            ));
        }
        if matches!(&ctx.quiescence_target, QuiescenceTarget::Allocation { .. }) {
            return self.observe_idle_reopen(ctx).await;
        }
        Ok(None)
    }

    async fn observe_idle_reopen(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverTarget>, SandboxStoreError> {
        let Some(receipt) = self.store.retained_reopen_receipt(&ctx.sandbox_id).await? else {
            return Ok(None);
        };
        let Some(parent) = self.store.get_sandbox(&ctx.sandbox_id).await? else {
            return Ok(None);
        };
        let target = ReceiverTarget::idle_reopen(ctx, &parent, &receipt);
        if let Some(target) = &target {
            if receipt.proof.expected_runtime.boot_id.as_deref()
                != Some(receipt.proof.observed_boot.as_str())
                && !self
                    .store
                    .bound_receiver_matches(ctx, &target.handle, &target.runtime)
                    .await?
            {
                return Ok(None);
            }
        }
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        if target.is_none()
            || self
                .store
                .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
                .await?
                .as_ref()
                != Some(ctx)
        {
            return Ok(None);
        }
        Ok(target)
    }

    async fn observe_image_update(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
        until: Instant,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some((parent, admitted)) = self.store.read_image_update_target(ctx).await? else {
            return Ok(None);
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        let dispatch = self.store.read_image_update_receiver_dispatch(ctx).await?;
        let (target, until) = if let Some(dispatch) = dispatch {
            let handle = layer3_adapter::RuntimeHandle::new(&dispatch.runtime_id);
            if !self
                .store
                .bound_receiver_matches(ctx, &handle, &dispatch.receiver)
                .await?
            {
                return Ok(None);
            }
            let Some(target) = ReceiverTarget::image_update_replacement(
                ctx,
                &parent,
                &admitted.original,
                admitted.generation,
                dispatch.runtime_id,
                dispatch.receiver,
            ) else {
                return Ok(None);
            };
            let until = match ctx.lease.phase {
                OpExecPhase::Executing => until,
                OpExecPhase::FencingRollback => {
                    let started = Instant::now();
                    let now = self
                        .store
                        .sandbox_phases("rotating")
                        .server_time_ms()
                        .await?;
                    let Some(anchor) = self.store.read_anchored_image_rollback(ctx).await? else {
                        return Ok(None);
                    };
                    if target.runtime.generation != anchor.generation {
                        return Ok(None);
                    }
                    let Some(anchor_until) =
                        self.active_deadline(scope, shard, started, now, anchor.deadline_at_ms)
                    else {
                        return Ok(None);
                    };
                    until.min(anchor_until)
                }
            };
            (target, until)
        } else {
            let Some(original) = ReceiverTarget::image_update_original(
                ctx,
                &parent,
                &admitted.original,
                admitted.generation,
            ) else {
                return Ok(None);
            };
            let prior_launch = match ctx.lease.phase {
                OpExecPhase::Executing => {
                    self.store
                        .image_update_permit(ctx, ImageUpdateEffect::StartTarget, None)
                        .await?
                }
                OpExecPhase::FencingRollback => {
                    if self
                        .store
                        .read_anchored_image_rollback(ctx)
                        .await?
                        .is_some()
                    {
                        return Ok(None);
                    }
                    self.store
                        .image_update_launch_permit_for_rollback(
                            ctx,
                            ImageUpdateEffect::StartTarget,
                        )
                        .await?
                }
            };
            if !matches!(prior_launch, Confirmed::Replayed(None)) {
                return Ok(None);
            }
            (original, until)
        };
        Ok(self.placement_deadline(scope, shard).and_then(|placement| {
            let until = until.min(placement);
            (Instant::now() < until).then_some(ReceiverGrant {
                target,
                write_fence: ctx.lease.op_fence,
                until,
            })
        }))
    }

    async fn operation_deadline(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        if ctx.resource != OperationResource::Sandbox
            || ctx.owner_epoch == 0
            || ctx.lease.owner_member != scope.member_instance_id
            || self.placement_deadline(scope, shard).is_none()
        {
            return Ok(None);
        }
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(ctx.lease.op_kind)?.as_str());
        let started = Instant::now();
        let now_ms = phases.server_time_ms().await?;
        let expires_at_ms = match ctx.lease.phase {
            OpExecPhase::Executing => ctx.lease.lease_until_ms.min(ctx.lease.deadline_at_ms),
            _ => ctx.lease.lease_until_ms,
        };
        if expires_at_ms <= now_ms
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
        Ok(self
            .active_deadline(scope, shard, started, now_ms, expires_at_ms)
            .map(|until| until.min(started + ActiveOpLease::LEASE_DURATION)))
    }

    async fn reserve_active(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
        purpose: ActiveReceiverPurpose,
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
            .reserve_active_credential_receiver(scope, sandbox, observed_epoch, purpose)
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
                purpose,
            } => {
                self.reserve_active(scope, sandbox, observed_epoch, purpose)
                    .await
            }
        }
    }

    async fn active_receiver_epoch(&self, sandbox: &Sandbox) -> Result<u64, SandboxStoreError> {
        self.store.active_receiver_epoch(&sandbox.id).await
    }

    async fn admitted_operation(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.store
            .read_admitted_sandbox_operation(&sandbox.id, sandbox_shard_id(sandbox.id.as_str()))
            .await
    }

    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || !matches!(
                &ctx.quiescence_target,
                QuiescenceTarget::Allocation {
                    claim: None,
                    controller: None,
                    ..
                }
            )
        {
            return Ok(None);
        }
        let Some(until) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let proven = match ctx.lease.phase {
            OpExecPhase::Executing => self.store.confirm_unbound_cold_create(ctx).await?,
            OpExecPhase::FencingRollback => {
                self.store.confirm_undispatched_create_rollback(ctx).await?
            }
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        Ok(self
            .placement_deadline(scope, shard)
            .map(|current| until.min(current))
            .filter(|until| proven && Instant::now() < *until))
    }

    async fn renew_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        match request {
            // The executing operation renews its own lease; prove it afresh.
            CustodyRequest::Operation(_) => self.confirm_grant(scope, request, grant).await,
            CustodyRequest::Active {
                sandbox, purpose, ..
            } => {
                let shard = sandbox_shard_id(sandbox.id.as_str());
                if self.placement_deadline(scope, shard).is_none() {
                    return Ok(None);
                }
                let started = Instant::now();
                let Some(renewed) = self
                    .store
                    .renew_active_receiver(scope, sandbox, grant.target.epoch, purpose)
                    .await?
                else {
                    return Ok(None);
                };
                if renewed.owner_epoch != grant.target.epoch
                    || renewed.write_fence != grant.write_fence
                {
                    return Ok(None);
                }
                Ok(self.active_deadline(
                    scope,
                    shard,
                    started,
                    renewed.server_now_ms,
                    renewed.expires_at_ms,
                ))
            }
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
            CustodyRequest::Active {
                sandbox, purpose, ..
            } => {
                let shard = sandbox_shard_id(sandbox.id.as_str());
                if self.placement_deadline(scope, shard).is_none() {
                    return Ok(None);
                }
                let started = Instant::now();
                let Some(current) = self
                    .store
                    .read_active_credential_receiver(scope, sandbox, grant.target.epoch, purpose)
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
