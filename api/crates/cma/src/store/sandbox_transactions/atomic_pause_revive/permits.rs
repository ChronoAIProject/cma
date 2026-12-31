use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::sandbox_transactions::pause_source::{
    pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::RuntimeTransitionPermit;
use mongodb::bson::{self, doc};

use super::readback::retained_snapshot_matches;
use super::{
    conflict, corrupt, db_unavailable, domain_error, executing_before_deadline, guarded_error,
    RetainedPermit,
};

impl MongoSandboxStore {
    /// Reconcile a committed Op 7 Resume before a replacement receiver is
    /// published, including after dispatch during executing recovery or rollback.
    pub(crate) async fn read_revive_resume_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let mut evidence = doc! {"op_runtime_transition_permit": {"$exists": true}};
        if ctx.lease.phase == OpExecPhase::Executing {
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
    // formal: core — Validate the persisted Home and match the actual binding before reading the retained permit. | sandbox_transactions::pause_source::pause_source_authority_matches
    pub(crate) async fn read_pause_suspend_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;

        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &ctx.quiescence_target
        else {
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
        let target = PauseReplayTarget {
            runtime_id,
            boot_id,
            home_identity,
            generation: ctx.runtime_generation,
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
        self.retained_permit(ctx, expected, proposed, RetainedPermit::Forward)
            .await
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, RetainedPermit::ReviveRollback)
            .await
    }

    async fn retained_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: RetainedPermit,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use layer3_adapter::RuntimeTransitionAction;

        let (status, source, action, effect) = match (&purpose, ctx.lease.op_kind) {
            (RetainedPermit::Forward, MajorOpKind::PauseSandbox) => (
                SandboxStatus::Pausing,
                expected.runtime.as_ref(),
                RuntimeTransitionAction::Suspend,
                "pause.suspend",
            ),
            (RetainedPermit::Forward, MajorOpKind::ReviveSandbox) => (
                SandboxStatus::Reviving,
                expected.lifecycle.suspended_runtime.as_deref(),
                RuntimeTransitionAction::Resume,
                "revive.resume",
            ),
            (RetainedPermit::ReviveRollback, MajorOpKind::ReviveSandbox)
                if ctx.lease.phase == OpExecPhase::FencingRollback
                    && ctx.runtime_generation
                        == expected.lifecycle.runtime_generation_high_water =>
            {
                (
                    SandboxStatus::Reviving,
                    expected.lifecycle.suspended_runtime.as_deref(),
                    RuntimeTransitionAction::Suspend,
                    "revive.rollback_suspend",
                )
            }
            _ => return Ok(Confirmed::Superseded),
        };
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != expected.id
            || !matches!(
                ctx.lease.phase,
                OpExecPhase::Executing | OpExecPhase::FencingRollback
            )
            || (matches!(purpose, RetainedPermit::Forward)
                && proposed.is_some()
                && ctx.lease.phase != OpExecPhase::Executing)
        {
            return Ok(Confirmed::Superseded);
        }
        let source = source.ok_or(SandboxStoreError::Conflict)?;
        let (field, provider_generation) = match purpose {
            RetainedPermit::Forward => {
                ("op_runtime_transition_permit", source.provision_generation)
            }
            RetainedPermit::ReviveRollback => (
                "op_revive_rollback_suspend_permit",
                Some(ctx.runtime_generation),
            ),
        };
        let controller = expected
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let key = ctx.keys().supervisor_operation_key(effect);
        let validate = |permit: &RuntimeTransitionPermit| -> Result<(), ApplyError> {
            if permit.operation_id != key.as_str()
                || permit.action != action
                || permit.runtime.0 != source.runtime_id
                || Some(permit.generation) != provider_generation
                || permit.controller_uid != controller.sandbox_uid
                || permit.resource_version.is_empty()
            {
                return Err(conflict());
            }
            Ok(())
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
            if ctx.lease.phase == OpExecPhase::Executing {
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
            if row.get_str("runtime_image").ok() != Some(source.runtime_version.as_str()) {
                return Err(corrupt(
                    "transition image disagrees with the retained runtime".into(),
                ));
            }
            if let Some(value) = row.get(field) {
                let permit = bson::deserialize_from_bson::<RuntimeTransitionPermit>(value.clone())
                    .map_err(|error| corrupt(error.to_string()))?;
                validate(&permit)?;
                // The original forward mutation is immutable. After it is
                // fenced, rollback may observe a newer status version of
                // the same running successor. Validate both identities.
                if matches!(purpose, RetainedPermit::Forward)
                    || proposed.is_none_or(|next| next == &permit)
                {
                    return Ok(Confirmed::Replayed(Some(permit)));
                }
                predicate.insert(field, value.clone());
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
        match staged {
            Ok(Confirmed::Applied(permit)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(permit)),
                CommitOutcome::Unknown(error) => {
                    let mut replay =
                        sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
                    if ctx.lease.phase == OpExecPhase::Executing {
                        replay.insert("$and", [executing_before_deadline()]);
                    }
                    replay.insert(
                        field,
                        bson::serialize_to_bson(&permit)
                            .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?,
                    );
                    self.read_sandbox_operation_commit(&session, replay, error)
                        .await?;
                    Ok(Confirmed::Replayed(permit))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(db_unavailable(error))
                }
            },
            outcome => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                outcome.map_err(domain_error)
            }
        }
    }
}

fn read_forward_permit(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    source: &layer2_core::sandbox::RuntimeBinding,
    row: &mongodb::bson::Document,
    action: layer3_adapter::RuntimeTransitionAction,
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
    if permit.operation_id != ctx.keys().supervisor_operation_key(effect).as_str()
        || permit.action != action
        || permit.runtime.0 != source.runtime_id
        || Some(permit.generation) != source.provision_generation
        || permit.controller_uid != native.sandbox_uid
        || permit.resource_version.is_empty()
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(permit)
}
