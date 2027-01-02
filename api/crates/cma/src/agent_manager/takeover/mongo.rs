use super::{CustodyRequest, ReceiverGrant, ReceiverGrantStore, ReceiverTarget};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{Confirmed, OperationContext, OperationResource, QuiescenceTarget},
};
use crate::store::{ActiveReceiverPurpose, MongoSandboxStore};
use cma_operation_runner::receiver::{
    idle_reopen_read, receiver_operation_expiry, receiver_remaining_ms, receiver_window_live,
    revive_dispatch_read, revive_receiver_read, takeover_read, IdleReopenRead, ReviveReceiverRead,
    TakeoverRead, TakeoverTarget,
};
use cma_operation_runner::receiver_claim_rules::{
    active_grant_kept, cold_create_evidence, earlier_deadline, grant_kept, grant_read,
    operation_custody_entry, undispatched_create_read, undispatched_create_source,
    ColdCreateEvidence, GrantPin, GrantRead, UndispatchedCreateRead,
};
use cma_operation_runner::routing::grant_scope_matches;
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{SandboxStore, SandboxStoreError},
        Sandbox,
    },
    sandbox_shard_id,
};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

mod image_update;

/// The existing Sandbox phase store owns the committed claim and its fence.
pub(crate) struct MongoOperationGrant {
    pub(crate) store: Arc<MongoSandboxStore>,
    pub(crate) routing: DispatchRouting,
}

impl MongoOperationGrant {
    // formal: blocked — Read the durable operation under its deadline, then the source that the plan names. | Async Store | Decided by cma_operation_runner::receiver::takeover_read and cma_operation_runner::receiver_claim_rules::cold_create_evidence. | agent_manager::takeover::mongo::revive_observation_checks_phase_before_decoding_dispatch
    async fn observe(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<ReceiverGrant>, SandboxStoreError> {
        let Some((persisted, until, row)) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let ctx = &persisted;
        let target = takeover_target(&ctx.quiescence_target);
        let target = match takeover_read(ctx.lease.op_kind, target) {
            TakeoverRead::Revive => self.observe_revive(ctx, &row).await?,
            TakeoverRead::Retained => ReceiverTarget::retained_operation(ctx),
            TakeoverRead::ColdCreate => {
                let parent = MongoSandboxStore::cold_create_receiver_from_row(ctx, &row)?;
                match cold_create_evidence(parent) {
                    ColdCreateEvidence::BoundNative(parent) => {
                        ReceiverTarget::cold_native_create(ctx, &parent)
                    }
                    ColdCreateEvidence::AllocatedRow => ReceiverTarget::allocated_operation(
                        ctx,
                        &MongoSandboxStore::create_receiver_from_row(ctx, &row)?,
                    ),
                }
            }
            TakeoverRead::AllocatedCreate => ReceiverTarget::allocated_operation(
                ctx,
                &MongoSandboxStore::create_receiver_from_row(ctx, &row)?,
            ),
            TakeoverRead::ImageUpdate => return self.observe_image_update(scope, ctx, until).await,
            TakeoverRead::NoReceiver => None,
        };
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        Ok(target
            .and_then(|target| self.clamped_grant(scope, shard, target, ctx.lease.op_fence, until)))
    }

    // formal: blocked — Decode the dispatch only in its phase, then carry out the selected store read. | Async Store | Decided by cma_operation_runner::receiver::revive_dispatch_read and cma_operation_runner::receiver::revive_receiver_read. | agent_manager::takeover::mongo::revive_observation_checks_phase_before_decoding_dispatch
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

    // formal: blocked — Read the receipt, the parent and the binding, then the admitted operation again. | Async Store | Decided by cma_operation_runner::receiver::idle_reopen_read and cma_operation_runner::fenced_timeout::OperationContext::renews_receiver_operation. | agent_manager::takeover::tests::idle_reopen_matches_the_admitted_boot_and_current_home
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

    // formal: blocked — Read the operation with the time of the server under one sampled start. | Async Store and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::operation_custody_entry, cma_operation_runner::fenced_timeout::OperationContext::renews_receiver_operation, cma_operation_runner::receiver::receiver_operation_expiry and cma_operation_runner::receiver_claim_rules::earlier_deadline. A missing held row returns the refusal of the phase store. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn operation_deadline(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<(OperationContext, Instant, mongodb::bson::Document)>, SandboxStoreError>
    {
        let shard = sandbox_shard_id(ctx.sandbox_id.as_str());
        if !operation_custody_entry(
            ctx.resource == OperationResource::Sandbox,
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
                    earlier(until, started + ActiveOpLease::LEASE_DURATION),
                    row,
                )
            }))
    }

    // formal: blocked — Reserve the Active receiver in the store under one sampled start. | Async Store and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::receiver_parent and cma_operation_runner::receiver::receiver_remaining_ms. An absent placement and an absent reservation pass through. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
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

    // formal: no decision — Sample the placement and the clock after the store has answered. | Routing view and Tokio clock | Decided by cma_operation_runner::receiver::receiver_remaining_ms and cma_operation_runner::receiver_claim_rules::earlier_deadline.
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
        let until = earlier(database_until, self.placement_deadline(scope, shard)?);
        live(until).then_some(until)
    }

    // formal: no decision — Sample the placement and the clock for a grant whose target is known. | Routing view and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::earlier_deadline and cma_operation_runner::receiver::receiver_window_live.
    fn clamped_grant(
        &self,
        scope: &WorkScope<'_>,
        shard: u16,
        target: ReceiverTarget,
        write_fence: u64,
        until: Instant,
    ) -> Option<ReceiverGrant> {
        let until = earlier(until, self.placement_deadline(scope, shard)?);
        live(until).then_some(ReceiverGrant {
            target,
            write_fence,
            until,
        })
    }

    // formal: blocked — Renew or read the Active grant in the store under one sampled start. | Async Store and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::grant_read and cma_operation_runner::receiver_claim_rules::active_grant_kept. An absent placement and an absent grant pass through. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn confirm_active_grant(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        grant: &ReceiverGrant,
        purpose: ActiveReceiverPurpose,
        read: GrantRead,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let shard = sandbox_shard_id(sandbox.id.as_str());
        if self.placement_deadline(scope, shard).is_none() {
            return Ok(None);
        }
        let started = Instant::now();
        let epoch = grant.target.epoch;
        let current = match read {
            GrantRead::RenewActive => {
                self.store
                    .renew_active_receiver(scope, sandbox, epoch, purpose)
                    .await?
            }
            GrantRead::ReadActive => {
                self.store
                    .read_active_credential_receiver(scope, sandbox, epoch, purpose)
                    .await?
            }
            GrantRead::ObserveOperation => return Ok(None),
        };
        let Some(current) = current.filter(|current| {
            active_grant_kept(
                epoch,
                grant.write_fence,
                current.owner_epoch,
                current.write_fence,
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

// formal: core — Name the recorded target and the presence of its Claim and controller. | Operation context | One to one, without a default. | cma_operation_runner::receiver::takeover_read
pub(super) fn takeover_target(target: &QuiescenceTarget) -> TakeoverTarget {
    match target {
        QuiescenceTarget::Allocation {
            claim, controller, ..
        } => TakeoverTarget::Allocation {
            claim_present: claim.is_some(),
            controller_present: controller.is_some(),
        },
        QuiescenceTarget::RetainedRuntime { .. } => TakeoverTarget::RetainedRuntime,
        QuiescenceTarget::AgentSlot { .. } => TakeoverTarget::AgentSlot,
    }
}

// formal: no decision — Borrow every field that a renewed grant must keep. | Grant record | Decided by cma_operation_runner::receiver_claim_rules::grant_kept.
fn grant_pin(grant: &ReceiverGrant) -> GrantPin<'_> {
    let target = &grant.target;
    GrantPin {
        handle: target.handle.as_str(),
        sandbox: &target.runtime.sandbox_id,
        generation: target.runtime.generation,
        boot: &target.runtime.boot_id,
        home: &target.runtime.home_identity,
        member: &target.member,
        epoch: target.epoch,
        write_fence: grant.write_fence,
    }
}

// formal: no decision — Measure how far the deadline passes its limit. | Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::earlier_deadline.
pub(super) fn earlier(until: Instant, limit: Instant) -> Instant {
    let excess = until.saturating_duration_since(limit);
    earlier_deadline(until, limit, excess.as_nanos())
}

// formal: no decision — Read the clock and measure the rest of the window. | Tokio clock | Decided by cma_operation_runner::receiver::receiver_window_live.
pub(super) fn live(until: Instant) -> bool {
    receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
}

#[async_trait::async_trait]
impl ReceiverGrantStore for MongoOperationGrant {
    // formal: blocked — Send each request to its own store read. | Async Store | No choice here. Each request has one reader. | agent_manager::takeover::mongo::revive_observation_checks_phase_before_decoding_dispatch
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

    // formal: blocked — Read the stored receiver epoch. | Async Store | No choice here. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn active_receiver_epoch(&self, sandbox: &Sandbox) -> Result<u64, SandboxStoreError> {
        self.store.active_receiver_epoch(&sandbox.id).await
    }

    // formal: blocked — Read the admitted operation of this Sandbox. | Async Store | No choice here. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn admitted_operation(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.store
            .read_admitted_sandbox_operation(&sandbox.id, sandbox_shard_id(sandbox.id.as_str()))
            .await
    }

    // formal: blocked — Read the durable proof that the phase names, then sample the placement and the clock. | Async Store, routing view and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::undispatched_create_source, cma_operation_runner::receiver_claim_rules::undispatched_create_read, cma_operation_runner::receiver_claim_rules::earlier_deadline and cma_operation_runner::receiver::receiver_window_live. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        let target = takeover_target(&ctx.quiescence_target);
        if !undispatched_create_source(ctx.lease.op_kind, target) {
            return Ok(None);
        }
        let Some((persisted, until, _)) = self.operation_deadline(scope, ctx).await? else {
            return Ok(None);
        };
        let proven = match undispatched_create_read(persisted.lease.phase) {
            UndispatchedCreateRead::Unbound => {
                self.store.confirm_unbound_cold_create(&persisted).await?
            }
            UndispatchedCreateRead::Rollback => {
                self.store
                    .confirm_undispatched_create_rollback(&persisted)
                    .await?
            }
        };
        if !proven {
            return Ok(None);
        }
        let shard = sandbox_shard_id(persisted.sandbox_id.as_str());
        Ok(self
            .placement_deadline(scope, shard)
            .map(|current| earlier(until, current))
            .filter(|until| live(*until)))
    }

    // formal: blocked — Extend the grant in the store, or observe the operation that renews its own lease. | Async Store | Decided by cma_operation_runner::receiver_claim_rules::grant_read. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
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
                let read = grant_read(true, true);
                self.confirm_active_grant(scope, sandbox, grant, purpose, read)
                    .await
            }
        }
    }

    // formal: blocked — Observe the operation or read the Active grant again. | Async Store | Decided by cma_operation_runner::receiver_claim_rules::grant_read and cma_operation_runner::receiver_claim_rules::grant_kept. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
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
                .filter(|current| grant_kept(grant_pin(grant), grant_pin(current)))
                .map(|current| current.until)),
            CustodyRequest::Active {
                sandbox, purpose, ..
            } => {
                let read = grant_read(true, false);
                self.confirm_active_grant(scope, sandbox, grant, purpose, read)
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
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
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
