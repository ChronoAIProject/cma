use super::{CustodyRequest, ReceiverGrant, ReceiverGrantStore, ReceiverTarget};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{Confirmed, OperationContext, OperationResource, QuiescenceTarget},
};
use crate::store::{
    ActiveReceiverPurpose, ImageUpdateBatchDispatch, ImageUpdateEffect, ImageUpdatePermit,
    MongoSandboxStore,
};
use cma_operation_runner::receiver::image_update_takeover::{
    observe_image_update, ImageRollbackAnchor, ImageUpdateReceiverPort,
};
use cma_operation_runner::receiver::{
    active_grant_numbers_match, idle_reopen_read, receiver_operation_expiry, receiver_remaining_ms,
    receiver_window_live, revive_dispatch_read, revive_receiver_read, takeover_operation_scope,
    takeover_read, IdleReopenRead, ReviveReceiverRead, TakeoverRead, TakeoverTarget,
};
use cma_operation_runner::routing::grant_scope_matches;
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{SandboxStore, SandboxStoreError},
        RuntimeBinding, Sandbox,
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
    // formal: core — Project the durable target and execute the selected Mongo read. | receiver::takeover_read
    async fn observe(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some((persisted, until, row)) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let ctx = &persisted;
        let target = match &ctx.quiescence_target {
            QuiescenceTarget::Allocation {
                claim, controller, ..
            } => TakeoverTarget::Allocation {
                claim_present: claim.is_some(),
                controller_present: controller.is_some(),
            },
            QuiescenceTarget::RetainedRuntime { .. } => TakeoverTarget::RetainedRuntime,
            QuiescenceTarget::AgentSlot { .. } => TakeoverTarget::AgentSlot,
        };
        let target = match takeover_read(ctx.lease.op_kind, target) {
            TakeoverRead::Revive => self.observe_revive(ctx, &row).await?,
            TakeoverRead::Retained => ReceiverTarget::retained_operation(ctx),
            TakeoverRead::ColdCreate => {
                match MongoSandboxStore::cold_create_receiver_from_row(ctx, &row)? {
                    Some(parent) => ReceiverTarget::cold_native_create(ctx, &parent),
                    None => ReceiverTarget::allocated_operation(
                        ctx,
                        &MongoSandboxStore::create_receiver_from_row(ctx, &row)?,
                    ),
                }
            }
            TakeoverRead::AllocatedCreate => ReceiverTarget::allocated_operation(
                ctx,
                &MongoSandboxStore::create_receiver_from_row(ctx, &row)?,
            ),
            TakeoverRead::ImageUpdate => return observe_image_update(self, scope, ctx, until).await,
            TakeoverRead::NoReceiver => None,
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        Ok(target
            .and_then(|target| self.clamped_grant(scope, shard, target, ctx.lease.op_fence, until)))
    }

    // formal: core — Apply the verified phase gate before BSON decoding, then execute the selected store read. | receiver::revive_receiver_read
    async fn observe_revive(
        &self,
        ctx: &OperationContext,
        row: &mongodb::bson::Document,
    ) -> Result<Option<ReceiverTarget>, SandboxStoreError> {
        let dispatch = if revive_dispatch_read(ctx.lease.phase) {
            MongoSandboxStore::revive_dispatch_from_row(ctx, row)?
        } else {
            None
        };
        let allocation = matches!(&ctx.quiescence_target, QuiescenceTarget::Allocation { .. });
        match revive_receiver_read(dispatch, allocation) {
            ReviveReceiverRead::VerifyDispatch(dispatch) => {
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
                Ok(ReceiverTarget::revive_replacement(
                    ctx,
                    dispatch.runtime_id,
                    dispatch.boot_id,
                    dispatch.home_identity,
                ))
            }
            ReviveReceiverRead::IdleReopen => self.observe_idle_reopen(ctx).await,
            ReviveReceiverRead::NoReceiver => Ok(None),
        }
    }

    // formal: core — Execute the binding read when required, then reload and compare the admitted operation. | receiver::idle_reopen_read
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
        let Some(IdleReopenRead {
            target,
            verify_binding_first,
        }) = idle_reopen_read(
            ReceiverTarget::idle_reopen(ctx, &parent, &receipt),
            receipt.proof.expected_runtime.boot_id.as_deref(),
            &receipt.proof.observed_boot,
        )
        else {
            return Ok(None);
        };
        if verify_binding_first
            && !self
                .store
                .bound_receiver_matches(ctx, &target.handle, &target.runtime)
                .await?
        {
            return Ok(None);
        }

        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        let admitted = self
            .store
            .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
            .await?;
        Ok(admitted
            .is_some_and(|persisted| persisted.renews_receiver_operation(ctx))
            .then_some(target))
    }

    // formal: core — Use the observed phase and server time to check the lease before reading a refusal or granting custody. | receiver::receiver_operation_expiry
    async fn operation_deadline(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<(OperationContext, Instant, mongodb::bson::Document)>, SandboxStoreError>
    {
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        if !takeover_operation_scope(
            &ctx.resource,
            ctx.owner_epoch,
            &ctx.lease.owner_member,
            scope.member_instance_id,
        ) || self.placement_deadline(scope, shard).is_none()
        {
            return Ok(None);
        }
        let started = Instant::now();
        let Some((persisted, now_ms, held)) =
            self.store.receiver_operation_observation(ctx).await?
        else {
            return Ok(None);
        };
        if !persisted.renews_receiver_operation(ctx) {
            return Ok(None);
        }
        let Some(expires_at_ms) = receiver_operation_expiry(
            persisted.lease.phase,
            persisted.lease.lease_until_ms,
            persisted.lease.deadline_at_ms,
            now_ms,
        ) else {
            return Ok(None);
        };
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

    // formal: core — Apply the signed grant interval and compare the sampled placement cap through receiver_window_live. | receiver::receiver_remaining_ms
    fn active_deadline(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        started: Instant,
        server_now_ms: i64,
        expires_at_ms: i64,
    ) -> Option<Instant> {
        let remaining_ms = receiver_remaining_ms(expires_at_ms, server_now_ms)?;
        let database_until = started.checked_add(Duration::from_millis(remaining_ms))?;
        let until = database_until.min(self.placement_deadline(scope, shard)?);
        receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
            .then_some(until)
    }

    // formal: core — Sample the placement and clock in order and return the exact live grant. | receiver::receiver_window_live
    fn clamped_grant(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        target: ReceiverTarget,
        write_fence: u64,
        until: Instant,
    ) -> Option<ReceiverGrant> {
        let until = until.min(self.placement_deadline(scope, shard)?);
        receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
            .then_some(ReceiverGrant {
                target,
                write_fence,
                until,
            })
    }

    // formal: core — Read or renew the active grant and check both observed numbers before projecting its deadline. | receiver::active_grant_numbers_match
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
            active_grant_numbers_match(
                (current.owner_epoch, current.write_fence),
                (grant.target.epoch, grant.write_fence),
            )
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

    // formal: core — Sample the routing view and retain its deadline only if the original grant scope holds. | routing::grant_scope_matches
    fn placement_deadline(&self, scope: &WorkScope<'_>, shard: u16) -> Option<Instant> {
        let view = self.routing.snapshot(Instant::now())?;
        let current = view.work_scope()?;
        grant_scope_matches(scope, &current, shard).then(|| view.valid_until())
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
            .filter(|until| {
                proven
                    && receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
            }))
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

#[cfg(test)]
#[tokio::test]
#[ignore = "requires a disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn revive_observation_checks_phase_before_decoding_dispatch() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use mongodb::bson::{doc, Bson};

    let (client, name, store) = database().await;
    let (_, routing) = DispatchRouting::standalone("fixture-member".into());
    let grant = MongoOperationGrant {
        store: Arc::new(store),
        routing,
    };
    let mut context = OperationContext {
        sandbox_id: layer2_core::SandboxId("sbx_revive_dispatch_observation".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-revive".into(),
            MajorOpKind::ReviveSandbox,
            "fixture-member".into(),
            1_000,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 2,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "fixture-runtime".into(),
            boot_id: "original-boot".into(),
            home_identity: "fixture-home".into(),
        },
    };

    let corrupt = doc! {
        "op_revive_dispatch": Bson::Null,
        "op_runtime_transition_permit": Bson::Null,
    };
    let executing = grant.observe_revive(&context, &corrupt).await;
    let absent = grant.observe_revive(&context, &doc! {}).await;

    context.lease.phase = OpExecPhase::FencingRollback;
    let rollback = grant.observe_revive(&context, &corrupt).await;
    client.database(&name).drop().await.unwrap();

    assert!(matches!(executing, Err(SandboxStoreError::Corrupt(_))));
    assert!(absent.unwrap().is_none());
    assert!(rollback.unwrap().is_none());
}

#[async_trait::async_trait]
impl ImageUpdateReceiverPort for MongoOperationGrant {
    type Parent = (Sandbox, RuntimeBinding, u64);
    type Dispatch = ImageUpdateBatchDispatch;
    type Target = ReceiverTarget;
    type Permit = ImageUpdatePermit;
    type Grant = ReceiverGrant;
    type Error = SandboxStoreError;

    // formal: no decision — Keep the actual parent, original binding and admitted generation from the Store row.
    async fn read_target(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::Parent>, Self::Error> {
        self.store
            .read_image_update_target(ctx)
            .await
            .map(|candidate| {
                candidate.map(|(parent, admitted)| (parent, admitted.original, admitted.generation))
            })
    }

    // formal: no decision — Return the existing dispatch Store observation.
    async fn read_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::Dispatch>, Self::Error> {
        self.store.read_image_update_receiver_dispatch(ctx).await
    }

    // formal: no decision — Pass the retained Runtime identity and handle to the Store binding check.
    async fn binding_matches(
        &self,
        ctx: &OperationContext,
        dispatch: &Self::Dispatch,
    ) -> Result<bool, Self::Error> {
        let handle = layer3_adapter::RuntimeHandle::new(&dispatch.runtime_id);
        self.store
            .bound_receiver_matches(ctx, &handle, &dispatch.receiver)
            .await
    }

    // formal: no decision — Delegate to the existing replacement receiver resolver with the exact dispatch.
    fn replacement(
        &self,
        ctx: &OperationContext,
        (parent, original, generation): &Self::Parent,
        dispatch: Self::Dispatch,
    ) -> Option<Self::Target> {
        ReceiverTarget::image_update_replacement(
            ctx,
            parent,
            original,
            *generation,
            dispatch.runtime_id,
            dispatch.receiver,
        )
    }

    // formal: no decision — Delegate to the existing original receiver resolver with the exact admitted binding.
    fn original(
        &self,
        ctx: &OperationContext,
        (parent, original, generation): &Self::Parent,
    ) -> Option<Self::Target> {
        ReceiverTarget::image_update_original(ctx, parent, original, *generation)
    }

    // formal: no decision — Read the generation from the actual receiver target.
    fn generation(&self, target: &Self::Target) -> u64 {
        target.runtime.generation
    }

    // formal: no decision — Return the existing rotating-phase Store clock sample.
    async fn server_time_ms(&self) -> Result<i64, Self::Error> {
        self.store.sandbox_phases("rotating").server_time_ms().await
    }

    // formal: no decision — Project the rollback row to its actual generation and stored deadline.
    async fn read_anchor(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageRollbackAnchor>, Self::Error> {
        self.store
            .read_anchored_image_rollback(ctx)
            .await
            .map(|row| {
                row.map(|anchor| ImageRollbackAnchor {
                    generation: anchor.generation,
                    deadline_at_ms: anchor.deadline_at_ms,
                })
            })
    }

    // formal: no decision — Request the original target launch observation during execution.
    async fn original_launch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.store
            .image_update_permit(ctx, ImageUpdateEffect::StartTarget, None)
            .await
    }

    // formal: no decision — Request the original target launch observation during rollback.
    async fn rollback_launch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.store
            .image_update_launch_permit_for_rollback(ctx, ImageUpdateEffect::StartTarget)
            .await
    }

    // formal: no decision — Delegate to the existing placement and Store deadline adapter.
    fn active_deadline(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        sampled_at: Instant,
        server_now_ms: i64,
        deadline_at_ms: i64,
    ) -> Option<Instant> {
        MongoOperationGrant::active_deadline(
            self,
            scope,
            shard,
            sampled_at,
            server_now_ms,
            deadline_at_ms,
        )
    }

    // formal: no decision — Delegate to the existing scoped grant construction and placement check.
    fn grant(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        target: Self::Target,
        fence: u64,
        until: Instant,
    ) -> Option<Self::Grant> {
        self.clamped_grant(scope, shard, target, fence, until)
    }
}
