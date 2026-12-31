use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::revive_readback_rules::{
    retained_target, RetainedTarget,
};
use cma_core_store::retained_provider_readback::rules::{
    provider_permit_matches, ExpectedProviderPermit, PermitAction, ProviderPermit,
};
use cma_core_store::retained_provider_readback::transition_permit_rules::{
    dispatch_open, retained_permit_request, retained_permit_route, stored_permit_use,
    PermitGeneration, PermitPurpose, PermitRuntime, StoredPermitUse,
};
use cma_core_store::sandbox_transactions::pause_source::{
    pause_source_authority_matches, RetainedPauseSource,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc};

use super::readback::retained_snapshot_matches;
use super::{
    corrupt, db_unavailable, executing_before_deadline, guarded_error,
};

impl MongoSandboxStore {
    /// Reconcile a committed Op 7 Resume before a replacement receiver is
    /// published, including after dispatch during executing recovery or rollback.
    pub(crate) async fn read_revive_resume_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let mut evidence = doc! {"op_runtime_transition_permit": {"$exists": true}};
        if dispatch_open(ctx.lease.phase) {
            evidence.insert("op_revive_rollback_suspend_permit", doc! {"$exists": false});
        }
        let Some((sandbox, row)) = self.read_revive_provider_source(ctx, evidence).await? else {
            return Ok(None);
        };
        let source = sandbox
            .retained_runtime_binding()
            .ok_or(SandboxStoreError::Conflict)?;
        read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            layer3_adapter::RuntimeTransitionAction::Resume,
            "revive.resume",
        )
        .map(Some)
    }

    /// Recover the admitted Suspend after the original boot has stopped.
    // formal: core — Route the pinned runtime and validate its Home before reading the retained permit. | retained_provider_readback::revive_readback_rules::retained_target
    pub(crate) async fn read_pause_suspend_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let Some(RetainedTarget::Pause(target)) = retained_target(
            MajorOpKind::PauseSandbox,
            &ctx.quiescence_target,
            ctx.runtime_generation,
        ) else {
            return Ok(None);
        };
        let Some((sandbox, row)) = self
            .read_retained_provider_row(
                ctx,
                MajorOpKind::PauseSandbox,
                SandboxStatus::Pausing,
                doc! {"op_runtime_transition_permit": {"$exists": true}},
            )
            .await?
        else {
            return Ok(None);
        };
        let source = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or(SandboxStoreError::Conflict)?;
        home.validate_for(&sandbox)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let retained = RetainedPauseSource {
            runtime_id: &source.runtime_id,
            boot_id: source.boot_id.as_deref(),
            home_identity: &home.home_identity,
            binding_generation: source.provision_generation,
            generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
            runtime_image: &source.runtime_version,
            stored_image: row.get_str("runtime_image").ok(),
        };
        if !pause_source_authority_matches(&retained, &target) {
            return Err(SandboxStoreError::Conflict);
        }
        read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            layer3_adapter::RuntimeTransitionAction::Suspend,
            "pause.suspend",
        )
        .map(Some)
    }

    /// Recover the original provider version or reserve the proposed version
    /// before the first runtime mutation. Only the committed version can be used.
    pub(crate) async fn retained_transition_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, PermitPurpose::Forward)
            .await
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, PermitPurpose::ReviveRollback)
            .await
    }

    // formal: core — Qualify the request and route before reading or settling the exact retained permit. | retained_provider_readback::transition_permit_rules::retained_permit_route
    async fn retained_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: PermitPurpose,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        use crate::store::sandbox_mongo::start_transaction;
        use crate::store::work_schema::sandbox_phase_filter;

        let Some(route) = retained_permit_route(
            purpose,
            ctx.lease.op_kind,
            ctx.lease.phase,
            ctx.runtime_generation,
            expected.lifecycle.runtime_generation_high_water,
        ) else {
            return Ok(Confirmed::Superseded);
        };
        if !retained_permit_request(
            &ctx.resource,
            ctx.sandbox_id.as_str(),
            expected.id.as_str(),
            purpose,
            proposed,
            ctx.lease.phase,
        ) {
            return Ok(Confirmed::Superseded);
        }
        let source = match route.source {
            PermitRuntime::Current => expected.runtime.as_ref(),
            PermitRuntime::Suspended => expected.lifecycle.suspended_runtime.as_deref(),
        }
        .ok_or(SandboxStoreError::Conflict)?;
        let controller = expected
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let (status, field) = (route.status, route.field);
        let key = ctx.keys().supervisor_operation_key(route.effect);
        let expected_permit = ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: route.action,
            runtime_id: &source.runtime_id,
            generation: match route.generation {
                PermitGeneration::Source => source.provision_generation,
                PermitGeneration::Operation => Some(ctx.runtime_generation),
            },
            controller_uid: &controller.sandbox_uid,
        };
        let validate = |permit: &RuntimeTransitionPermit| -> Result<(), ApplyError> {
            check_provider_permit(permit, &expected_permit).map_err(ApplyError::Domain)
        };
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let staged = async {
            let id = ctx.resource_id();
            match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let mut predicate = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)
                .map_err(ApplyError::Domain)?;
            if dispatch_open(ctx.lease.phase) {
                predicate.insert(
                    "$and",
                    [doc! {
                        "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                    }],
                );
            }
            let Some(row) = self
                .sandboxes
                .find_one(predicate.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(Confirmed::Superseded);
            };
            if !retained_snapshot_matches(&row, expected)? {
                return Ok(Confirmed::Superseded);
            }
            if cma_core_store::rules::retained_text(
                row.get_str("runtime_image").ok(),
                &source.runtime_version,
            )
            .is_err()
            {
                return Err(corrupt(
                    "transition image disagrees with the retained runtime".into(),
                ));
            }
            let stored_value = row.get(field);
            let stored = stored_value
                .cloned()
                .map(bson::deserialize_from_bson::<RuntimeTransitionPermit>)
                .transpose()
                .map_err(|error| corrupt(error.to_string()))?;
            if let Some(permit) = &stored {
                validate(permit)?;
            }
            // Forward permits stay immutable. Only rollback of the same
            // successor can replace its recorded provider version.
            match stored_permit_use(purpose, stored.as_ref(), proposed, |current, next| {
                current == next
            }) {
                StoredPermitUse::Replay => return Ok(Confirmed::Replayed(stored)),
                StoredPermitUse::Reserve => {}
                StoredPermitUse::Replace => {
                    predicate.insert(field, stored_value.cloned());
                }
            }
            let Some(permit) = proposed else {
                return Ok(Confirmed::Replayed(None));
            };
            validate(permit)?;
            let encoded =
                bson::serialize_to_bson(permit).map_err(|error| corrupt(error.to_string()))?;
            match transition_with_fence_where(
                &self.sandboxes,
                &mut session,
                id,
                ctx.lease.op_fence,
                status.as_str(),
                predicate,
                doc! {"$set": {field: encoded}},
            )
            .await
            .map_err(guarded_error)?
            {
                TransitionOutcome::Applied => Ok(Confirmed::Applied(Some(permit.clone()))),
                TransitionOutcome::StaleFence => Ok(Confirmed::StaleFence),
                TransitionOutcome::Superseded => Ok(Confirmed::Superseded),
            }
        }
        .await;
        self.settle_retained_write(&mut session, staged, |permit| {
            let mut replay = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
            if dispatch_open(ctx.lease.phase) {
                replay.insert("$and", [executing_before_deadline()]);
            }
            replay.insert(
                field,
                bson::serialize_to_bson(permit)
                    .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
            );
            Ok(replay)
        })
        .await
    }
}

// formal: core — Decode the original permit and check its actual provider coordinates before returning it. | retained_provider_readback::rules::provider_permit_matches
fn read_forward_permit(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    source: &layer2_core::sandbox::RuntimeBinding,
    row: &mongodb::bson::Document,
    action: RuntimeTransitionAction,
    effect: &str,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .ok_or(SandboxStoreError::Conflict)?;
    let permit: RuntimeTransitionPermit = bson::deserialize_from_document(
        row.get_document("op_runtime_transition_permit")
            .map_err(|_| SandboxStoreError::Conflict)?
            .clone(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let key = ctx.keys().supervisor_operation_key(effect);
    check_provider_permit(
        &permit,
        &ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: permit_action(action),
            runtime_id: &source.runtime_id,
            generation: source.provision_generation,
            controller_uid: &native.sandbox_uid,
        },
    )?;
    Ok(permit)
}

// formal: no decision — Carry each runtime transition action into the matching permit tag.
fn permit_action(action: RuntimeTransitionAction) -> PermitAction {
    match action {
        RuntimeTransitionAction::Suspend => PermitAction::Suspend,
        RuntimeTransitionAction::Resume => PermitAction::Resume,
    }
}

// formal: core — Match the complete observed permit against the exact requested provider coordinates. | retained_provider_readback::rules::provider_permit_matches
fn check_provider_permit(
    permit: &RuntimeTransitionPermit,
    expected: &ExpectedProviderPermit<'_>,
) -> Result<(), SandboxStoreError> {
    let observed = ProviderPermit {
        operation_id: &permit.operation_id,
        action: permit_action(permit.action),
        runtime_id: &permit.runtime.0,
        generation: permit.generation,
        controller_uid: &permit.controller_uid,
        resource_version: &permit.resource_version,
    };
    if provider_permit_matches(&observed, expected) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}
