use super::{
    reopen_receipt, CustodyRequest, ReceiverGrant, ReceiverGrantStore, ReceiverTarget,
    TakeoverParent,
};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{Confirmed, OperationContext},
};
use crate::store::{
    ActiveReceiverPurpose, ImageUpdateBatchDispatch, ImageUpdateEffect, ImageUpdatePermit,
    MongoSandboxStore,
};
use cma_operation_runner::receiver::custody;
use cma_operation_runner::receiver::image_update_takeover::{
    ImageRollbackAnchor, ImageUpdateReceiverPort,
};
use cma_operation_runner::receiver::operation_takeover::{
    active_deadline, clamped_grant, confirm_active, observe_operation, observe_undispatched_create,
    reserve_active, ActiveGrantCheck, ActiveGrantReadback, OperationTakeoverPort,
};
use cma_operation_runner::receiver::receiver_identity_evidence_matches;
use cma_operation_runner::routing::grant_scope_matches;
use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        store::{SandboxStore, SandboxStoreError},
        RetainedReopenReceipt, RuntimeBinding, Sandbox,
    },
    sandbox_shard_id,
};
use std::sync::Arc;
use tokio::time::Instant;

/// The existing Sandbox phase store owns the committed claim and its fence.
pub(crate) struct MongoOperationGrant {
    pub(crate) store: Arc<MongoSandboxStore>,
    pub(crate) routing: DispatchRouting,
}

impl MongoOperationGrant {
    // formal: core — Sample the routing view and retain its deadline only if the original grant scope holds. | routing::grant_scope_matches
    fn placement_deadline(&self, scope: &WorkScope<'_>, shard: u16) -> Option<Instant> {
        let view = self.routing.snapshot(Instant::now())?;
        let current = view.work_scope()?;
        grant_scope_matches(scope, &current, shard).then(|| view.valid_until())
    }
}

/// Translate the receiver's effect to the corresponding store purpose.
// formal: blocked — Map the two receiver effects by name at the store boundary. | cma_operation_runner::receiver::custody::ActiveReceiverPurpose | The type of the Runner has no proved form. | agent_manager::takeover::store_port::purpose_tests::each_requested_effect_keeps_its_name
fn stored_purpose(purpose: custody::ActiveReceiverPurpose) -> ActiveReceiverPurpose {
    match purpose {
        custody::ActiveReceiverPurpose::CredentialDelivery => {
            ActiveReceiverPurpose::CredentialDelivery
        }
        custody::ActiveReceiverPurpose::Workspace => ActiveReceiverPurpose::Workspace,
    }
}

#[cfg(test)]
mod purpose_tests {
    use super::*;

    #[test]
    fn each_requested_effect_keeps_its_name() {
        assert_eq!(
            stored_purpose(custody::ActiveReceiverPurpose::CredentialDelivery),
            ActiveReceiverPurpose::CredentialDelivery
        );
        assert_eq!(
            stored_purpose(custody::ActiveReceiverPurpose::Workspace),
            ActiveReceiverPurpose::Workspace
        );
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
            CustodyRequest::Operation(ctx) => observe_operation(self, scope, ctx).await,
            CustodyRequest::Active {
                sandbox,
                observed_epoch,
                purpose,
            } => {
                reserve_active(
                    self,
                    scope,
                    sandbox,
                    observed_epoch,
                    stored_purpose(purpose),
                )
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

    // formal: core — Keep the undispatched observation on its exact typed allocation. | receiver::receiver_operation_expiry
    async fn undispatched_create(
        &self,
        scope: &WorkScope<'_>,
        ctx: &OperationContext,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        observe_undispatched_create(self, scope, ctx).await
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
                confirm_active(
                    self,
                    scope,
                    sandbox,
                    stored_purpose(purpose),
                    ActiveGrantCheck::Renew,
                    (grant.target.epoch, grant.write_fence),
                )
                .await
            }
        }
    }

    // formal: core — Compare the observed operation grant with the exact pin before taking its deadline. | receiver::receiver_identity_evidence_matches
    async fn confirm_grant(
        &self,
        scope: &WorkScope<'_>,
        request: CustodyRequest<'_>,
        grant: &ReceiverGrant,
    ) -> Result<Option<Instant>, SandboxStoreError> {
        match request {
            CustodyRequest::Operation(ctx) => {
                let Some(current) = observe_operation(self, scope, ctx).await? else {
                    return Ok(None);
                };
                Ok(
                    receiver_identity_evidence_matches(grant.identity(), current.identity())
                        .then_some(current.until),
                )
            }
            CustodyRequest::Active {
                sandbox, purpose, ..
            } => {
                confirm_active(
                    self,
                    scope,
                    sandbox,
                    stored_purpose(purpose),
                    ActiveGrantCheck::Read,
                    (grant.target.epoch, grant.write_fence),
                )
                .await
            }
        }
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires a disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn revive_observation_checks_phase_before_decoding_dispatch() {
    use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use cma_operation_runner::receiver::operation_takeover::observe_revive;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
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
    let executing = observe_revive(&grant, &context, &corrupt).await;
    let absent = observe_revive(&grant, &context, &doc! {}).await;

    context.lease.phase = OpExecPhase::FencingRollback;
    let rollback = observe_revive(&grant, &context, &corrupt).await;
    client.database(&name).drop().await.unwrap();

    assert!(matches!(executing, Err(SandboxStoreError::Corrupt(_))));
    assert!(absent.unwrap().is_none());
    assert!(rollback.unwrap().is_none());
}

#[async_trait::async_trait]
impl OperationTakeoverPort for MongoOperationGrant {
    type HeldRow = mongodb::bson::Document;
    type ReviveDispatch = (String, String, String);
    type IdleReceipt = RetainedReopenReceipt;
    type ParentRecord = Sandbox;
    type ActivePurpose = ActiveReceiverPurpose;

    // formal: no decision — Forward the same scope and shard to the placement observation.
    fn placement_deadline(&self, scope: &WorkScope<'_>, shard: u16) -> Option<Instant> {
        MongoOperationGrant::placement_deadline(self, scope, shard)
    }

    // formal: no decision — Return the Store context, clock and held row unchanged.
    async fn observe_lease(
        &self,
        expected: &OperationContext,
    ) -> Result<Option<(OperationContext, i64, Option<Self::HeldRow>)>, Self::Error> {
        self.store.receiver_operation_observation(expected).await
    }

    // formal: core — Use the transitional status for the original requested operation and preserve the phase Store diagnostic. | receiver::sandbox_worker_status
    async fn confirm_missing_lease(
        &self,
        requested: &OperationContext,
        persisted: &OperationContext,
    ) -> Result<(), Self::Error> {
        self.store
            .sandbox_phases(persisted_sandbox_status(requested.lease.op_kind)?.as_str())
            .confirm_claim(persisted)
            .await?;
        Ok(())
    }

    // formal: no decision — Return the existing target reconstruction for the exact retained operation.
    fn retained_target(&self, ctx: &OperationContext) -> Option<Self::Target> {
        ReceiverTarget::retained_operation(ctx)
    }

    // formal: no decision — Preserve absence of a cold parent separately from a present parent without an admitted target.
    fn cold_target(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
    ) -> Result<Option<Option<Self::Target>>, Self::Error> {
        Ok(MongoSandboxStore::cold_create_receiver_from_row(ctx, row)?
            .map(|parent| ReceiverTarget::cold_native_create(ctx, &TakeoverParent(&parent))))
    }

    // formal: no decision — Decode the allocated parent and return its existing qualified target.
    fn allocated_target(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
    ) -> Result<Option<Self::Target>, Self::Error> {
        let parent = MongoSandboxStore::create_receiver_from_row(ctx, row)?;
        Ok(ReceiverTarget::allocated_operation(
            ctx,
            &TakeoverParent(&parent),
        ))
    }

    // formal: no decision — Carry only the runtime, boot and Home from the Store dispatch.
    fn decode_revive_dispatch(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
    ) -> Result<Option<Self::ReviveDispatch>, Self::Error> {
        Ok(
            MongoSandboxStore::revive_dispatch_from_row(ctx, row)?.map(|dispatch| {
                (
                    dispatch.runtime_id,
                    dispatch.boot_id,
                    dispatch.home_identity,
                )
            }),
        )
    }

    // formal: no decision — Pack the pinned generation and actual dispatch for the Store binding check.
    fn revive_binding_matches(
        &self,
        ctx: &OperationContext,
        row: &Self::HeldRow,
        (runtime_id, boot_id, home_identity): &Self::ReviveDispatch,
    ) -> Result<bool, Self::Error> {
        let handle = layer3_adapter::RuntimeHandle::new(runtime_id);
        let runtime = layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: ctx.sandbox_id.to_string(),
            generation: ctx.runtime_generation,
            boot_id: boot_id.clone(),
            home_identity: home_identity.clone(),
        };
        MongoSandboxStore::bound_receiver_matches_row(row, ctx, &handle, &runtime)
    }

    // formal: no decision — Return the existing replacement constructor with the exact dispatch.
    fn revive_target(
        &self,
        ctx: &OperationContext,
        (runtime_id, boot_id, home_identity): Self::ReviveDispatch,
    ) -> Option<Self::Target> {
        ReceiverTarget::revive_replacement(ctx, runtime_id, boot_id, home_identity)
    }

    // formal: no decision — Read the retained Reopen receipt for the pinned parent.
    async fn read_idle_receipt(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::IdleReceipt>, Self::Error> {
        self.store.retained_reopen_receipt(&ctx.sandbox_id).await
    }

    // formal: no decision — Read the Sandbox named by the same pin.
    async fn read_idle_parent(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<Self::ParentRecord>, Self::Error> {
        self.store.get_sandbox(&ctx.sandbox_id).await
    }

    // formal: no decision — Return the existing receiver qualification for the actual parent and receipt.
    fn idle_target(
        &self,
        ctx: &OperationContext,
        parent: &Self::ParentRecord,
        receipt: &Self::IdleReceipt,
    ) -> Option<Self::Target> {
        ReceiverTarget::idle_reopen(ctx, &TakeoverParent(parent), reopen_receipt(receipt))
    }

    // formal: no decision — Borrow both exact boot fields from the same retained receipt.
    fn idle_receipt_boots<'a>(&self, receipt: &'a Self::IdleReceipt) -> (Option<&'a str>, &'a str) {
        (
            receipt.proof.expected_runtime.boot_id.as_deref(),
            &receipt.proof.observed_boot,
        )
    }

    // formal: no decision — Apply the existing Store binding observation to the exact target.
    async fn idle_binding_matches(
        &self,
        ctx: &OperationContext,
        target: &Self::Target,
    ) -> Result<bool, Self::Error> {
        self.store
            .bound_receiver_matches(ctx, &target.handle, &target.runtime)
            .await
    }

    // formal: no decision — Reload the same Sandbox and shard through the Store.
    async fn read_admitted_operation(
        &self,
        ctx: &OperationContext,
        shard: u16,
    ) -> Result<Option<OperationContext>, Self::Error> {
        self.store
            .read_admitted_sandbox_operation(&ctx.sandbox_id, shard)
            .await
    }

    // formal: no decision — Borrow the exact ID of the stored parent.
    fn sandbox_id<'a>(&self, parent: &'a Self::ParentRecord) -> &'a layer2_core::SandboxId {
        &parent.id
    }

    // formal: no decision — Apply the existing constructor to the original parent, member and epoch.
    fn active_target(
        &self,
        parent: &Self::ParentRecord,
        member: &str,
        epoch: u64,
    ) -> Option<Self::Target> {
        ReceiverTarget::active(&TakeoverParent(parent), member, epoch)
    }

    // formal: no decision — Carry the exact committed coordinates and Store clock from the requested effect.
    async fn reserve_active(
        &self,
        scope: &WorkScope<'_>,
        parent: &Self::ParentRecord,
        epoch: u64,
        purpose: Self::ActivePurpose,
    ) -> Result<Option<ActiveGrantReadback>, Self::Error> {
        Ok(self
            .store
            .reserve_active_credential_receiver(scope, parent, epoch, purpose)
            .await?
            .map(|grant| ActiveGrantReadback {
                owner_epoch: grant.owner_epoch,
                write_fence: grant.write_fence,
                server_now_ms: grant.server_now_ms,
                expires_at_ms: grant.expires_at_ms,
            }))
    }

    // formal: no decision — Carry the exact committed coordinates and Store clock from the requested effect.
    async fn read_active(
        &self,
        scope: &WorkScope<'_>,
        parent: &Self::ParentRecord,
        epoch: u64,
        purpose: Self::ActivePurpose,
    ) -> Result<Option<ActiveGrantReadback>, Self::Error> {
        Ok(self
            .store
            .read_active_credential_receiver(scope, parent, epoch, purpose)
            .await?
            .map(|grant| ActiveGrantReadback {
                owner_epoch: grant.owner_epoch,
                write_fence: grant.write_fence,
                server_now_ms: grant.server_now_ms,
                expires_at_ms: grant.expires_at_ms,
            }))
    }

    // formal: no decision — Carry the exact committed coordinates and Store clock from the requested effect.
    async fn renew_active(
        &self,
        scope: &WorkScope<'_>,
        parent: &Self::ParentRecord,
        epoch: u64,
        purpose: Self::ActivePurpose,
    ) -> Result<Option<ActiveGrantReadback>, Self::Error> {
        Ok(self
            .store
            .renew_active_receiver(scope, parent, epoch, purpose)
            .await?
            .map(|grant| ActiveGrantReadback {
                owner_epoch: grant.owner_epoch,
                write_fence: grant.write_fence,
                server_now_ms: grant.server_now_ms,
                expires_at_ms: grant.expires_at_ms,
            }))
    }

    // formal: no decision — Construct the grant from the exact observed target, fence and bounded deadline.
    fn active_grant(&self, target: Self::Target, fence: u64, until: Instant) -> Self::Grant {
        ReceiverGrant {
            target,
            write_fence: fence,
            until,
        }
    }

    // formal: no decision — Return the existing executing cold Create confirmation.
    async fn confirm_cold_execution(&self, ctx: &OperationContext) -> Result<bool, Self::Error> {
        self.store.confirm_unbound_cold_create(ctx).await
    }

    // formal: no decision — Return the existing undispatched rollback confirmation.
    async fn confirm_cold_rollback(&self, ctx: &OperationContext) -> Result<bool, Self::Error> {
        self.store.confirm_undispatched_create_rollback(ctx).await
    }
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
            &TakeoverParent(parent),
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
        ReceiverTarget::image_update_original(ctx, &TakeoverParent(parent), original, *generation)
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
        active_deadline(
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
        clamped_grant(self, scope, shard, target, fence, until)
    }
}
