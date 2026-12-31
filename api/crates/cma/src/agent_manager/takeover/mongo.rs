use super::{CustodyRequest, ReceiverGrant, ReceiverGrantStore, ReceiverTarget};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{Confirmed, OperationContext, OperationResource, QuiescenceTarget},
};
use crate::store::{ActiveReceiverPurpose, MongoSandboxStore, OwnedLeaseRenewal};
use cma_sandbox_ops::revive_acquisition::{
    plan_late_revive_grant, ReviveGrantAction, STARTUP_RECEIVER_REFRESH_MS,
};
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{SandboxStore, SandboxStoreError},
        Sandbox,
    },
    sandbox_shard_id,
};
use layer3_adapter::owner_protocol::SANDBOX_STARTUP_RECEIVER_LEASE_MS;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

mod image_update;

/// The existing Sandbox phase store owns the committed claim and its fence.
pub(crate) struct MongoOperationGrant {
    pub(crate) store: Arc<MongoSandboxStore>,
    pub(crate) routing: DispatchRouting,
}

pub(super) fn renews_operation(persisted: &OperationContext, expected: &OperationContext) -> bool {
    persisted.lease.renews(&expected.lease)
        && *persisted
            == OperationContext {
                lease: persisted.lease.clone(),
                ..expected.clone()
            }
}

impl MongoOperationGrant {
    async fn observe(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some((persisted, until, row)) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let ctx = &persisted;
        let target = match (&ctx.quiescence_target, ctx.lease.op_kind, ctx.lease.phase) {
            (_, MajorOpKind::ReviveSandbox, _) => self.observe_revive(ctx, &row).await?,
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
            ) => match MongoSandboxStore::cold_create_receiver_from_row(ctx, &row)? {
                Some(parent) => ReceiverTarget::cold_native_create(ctx, &parent),
                None => ReceiverTarget::allocated_operation(
                    ctx,
                    &MongoSandboxStore::create_receiver_from_row(ctx, &row)?,
                ),
            },
            (
                QuiescenceTarget::Allocation { .. },
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox,
                _,
            ) => ReceiverTarget::allocated_operation(
                ctx,
                &MongoSandboxStore::create_receiver_from_row(ctx, &row)?,
            ),
            (QuiescenceTarget::Allocation { .. }, MajorOpKind::UpdateSandboxImage, _) => {
                return self.observe_image_update(scope, ctx, until).await;
            }
            _ => None,
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        Ok(target
            .and_then(|target| self.clamped_grant(scope, shard, target, ctx.lease.op_fence, until)))
    }

    async fn observe_revive(
        &self,
        ctx: &OperationContext,
        row: &mongodb::bson::Document,
    ) -> Result<Option<ReceiverTarget>, SandboxStoreError> {
        let dispatch = if ctx.lease.phase == OpExecPhase::Executing {
            MongoSandboxStore::revive_dispatch_from_row(ctx, row)?
        } else {
            None
        };
        if let Some(dispatch) = dispatch {
            let handle = layer3_adapter::RuntimeHandle::new(&dispatch.runtime_id);
            let runtime = layer3_adapter::wire::v4::RuntimeIdentity {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                boot_id: dispatch.boot_id.clone(),
                home_identity: dispatch.home_identity.clone(),
            };
            if !MongoSandboxStore::bound_receiver_matches_row(row, ctx, &handle, &runtime)? {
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
            || !self
                .store
                .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
                .await?
                .is_some_and(|persisted| renews_operation(&persisted, ctx))
        {
            return Ok(None);
        }
        Ok(target)
    }

    async fn operation_deadline(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<(OperationContext, Instant, mongodb::bson::Document)>, SandboxStoreError>
    {
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        if ctx.resource != OperationResource::Sandbox
            || ctx.owner_epoch == 0
            || ctx.lease.owner_member != scope.member_instance_id
            || self.placement_deadline(scope, shard).is_none()
        {
            return Ok(None);
        }
        let started = Instant::now();
        let Some((persisted, now_ms, held)) =
            self.store.receiver_operation_observation(ctx).await?
        else {
            return Ok(None);
        };
        if !renews_operation(&persisted, ctx) {
            return Ok(None);
        }
        let expires_at_ms = match persisted.lease.phase {
            OpExecPhase::Executing => persisted
                .lease
                .lease_until_ms
                .min(persisted.lease.deadline_at_ms),
            _ => persisted.lease.lease_until_ms,
        };
        if expires_at_ms <= now_ms {
            return Ok(None);
        }
        let Some(row) = held else {
            // Preserve the phase store's stale-fence and malformed-record diagnostics.
            self.store
                .sandbox_phases(persisted_sandbox_status(ctx.lease.op_kind)?.as_str())
                .confirm_claim(&persisted)
                .await?;
            return Ok(None);
        };
        Ok(self
            .active_deadline(scope, shard, started, now_ms, expires_at_ms)
            .map(|until| {
                (
                    persisted,
                    until.min(started + ActiveOpLease::LEASE_DURATION),
                    row,
                )
            }))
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

    fn clamped_grant(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        target: ReceiverTarget,
        write_fence: u64,
        until: Instant,
    ) -> Option<ReceiverGrant> {
        let until = until.min(self.placement_deadline(scope, shard)?);
        (Instant::now() < until).then_some(ReceiverGrant {
            target,
            write_fence,
            until,
        })
    }

    async fn confirm_active_grant(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        grant: &ReceiverGrant,
        purpose: ActiveReceiverPurpose,
        renew: bool,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let shard = sandbox_shard_id(sandbox.id.as_str());
        if self.placement_deadline(scope, shard).is_none() {
            return Ok(None);
        }
        let started = Instant::now();
        let current = if renew {
            self.store
                .renew_active_receiver(scope, sandbox, grant.target.epoch, purpose)
                .await?
        } else {
            self.store
                .read_active_credential_receiver(scope, sandbox, grant.target.epoch, purpose)
                .await?
        };
        let Some(current) = current.filter(|current| {
            current.owner_epoch == grant.target.epoch && current.write_fence == grant.write_fence
        }) else {
            return Ok(None);
        };
        Ok(self.active_deadline(
            scope,
            shard,
            started,
            current.server_now_ms,
            current.expires_at_ms,
        ))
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
        let Some((persisted, until, _)) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let proven = match persisted.lease.phase {
            OpExecPhase::Executing => self.store.confirm_unbound_cold_create(&persisted).await?,
            OpExecPhase::FencingRollback => {
                self.store
                    .confirm_undispatched_create_rollback(&persisted)
                    .await?
            }
        };
        let shard = sandbox_shard_id(persisted.sandbox_id.as_str());
        Ok(self
            .placement_deadline(scope, shard)
            .map(|current| until.min(current))
            .filter(|until| proven && Instant::now() < *until))
    }

    // formal: blocked — Mongo and routing refresh the exact eligible operation before a challenge, then reobserve its durable grant. | revive_acquisition::plan_late_revive_grant
    async fn refresh_startup_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let CustodyRequest::Operation(ctx) = request else {
            return Ok(None);
        };
        if !request.startup_eligible() {
            return Ok(None);
        }
        let Some(confirmed_until) = self.confirm_grant(scope, request, grant).await? else {
            return Ok(None);
        };
        let sampled = Instant::now();
        let Some((persisted, server_ms, Some(_))) =
            self.store.receiver_operation_observation(ctx).await?
        else {
            return Ok(None);
        };
        if !renews_operation(&persisted, ctx) {
            return Ok(None);
        }
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        let Some(placement_until) = self.placement_deadline(scope, shard) else {
            return Ok(None);
        };
        let elapsed_ms = i64::try_from(sampled.elapsed().as_millis()).unwrap_or(i64::MAX);
        let now_ms = server_ms.saturating_add(elapsed_ms);
        let placement_ms = i64::try_from(
            placement_until
                .saturating_duration_since(Instant::now())
                .as_millis(),
        )
        .unwrap_or(i64::MAX);
        let startup_ms = i64::try_from(SANDBOX_STARTUP_RECEIVER_LEASE_MS)
            .expect("startup receiver lease fits signed clock");
        let refresh_ms = i64::try_from(STARTUP_RECEIVER_REFRESH_MS)
            .expect("startup receiver refresh horizon fits signed clock");
        let ReviveGrantAction::Refresh {
            operation,
            placement,
        } = plan_late_revive_grant(
            persisted.lease.deadline_at_ms.saturating_sub(now_ms),
            persisted.lease.lease_until_ms.saturating_sub(now_ms),
            placement_ms,
            startup_ms,
            refresh_ms,
            true,
        )
        else {
            return Ok(Some(confirmed_until.min(placement_until)));
        };
        if operation {
            let status = persisted_sandbox_status(persisted.lease.op_kind)?;
            let phases = self.store.sandbox_phases(status.as_str());
            if matches!(
                phases.renew_owned_operation_lease(&persisted).await?,
                OwnedLeaseRenewal::Mismatch
            ) {
                return Ok(None);
            }
        }
        if placement {
            self.routing
                .refresh_placement_view(Duration::from_millis(STARTUP_RECEIVER_REFRESH_MS))
                .await;
        }
        self.confirm_grant(scope, request, grant).await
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
                self.confirm_active_grant(scope, sandbox, grant, purpose, true)
                    .await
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
                self.confirm_active_grant(scope, sandbox, grant, purpose, false)
                    .await
            }
        }
    }
}
