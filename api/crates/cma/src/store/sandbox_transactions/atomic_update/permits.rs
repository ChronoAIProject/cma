use super::{
    conflict, corrupt, guarded, read_target, ApplyError, ImageUpdateRollback, ImageUpdateTarget,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
pub(crate) use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_core_store::sandbox_transactions::image_update_permit::{
    closed_launch_matches, predecessor_matches, replay_stored_permit, rollback_reservation_valid,
    transition_predecessor, ClosedLaunch, PermitGeneration, PredecessorIdentity, TransitionIdentity,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::{RetainedStartupPolicyPredecessor, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdatePermit {
    pub(crate) transition: RuntimeTransitionPermit,
    pub(crate) predecessor: Option<RetainedStartupPolicyPredecessor>,
}

impl MongoSandboxStore {
    /// Read a prior launch permit for physical fencing in R2. The caller
    /// can use this only to close dispatch, including after expiry.
    pub(crate) async fn image_update_launch_permit_for_rollback(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        if !effect.route().rollback_read_allowed(ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .image_update_permit_in(&mut session, ctx, effect, None, None, true)
            .await;
        session.abort_guarded().await.map_err(unavailable)?;
        result.map_err(|error| match error {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => unavailable(error),
        })
    }

    /// The adapter may inspect provider state between the read and the write.
    /// Dispatch uses only the permit confirmed by the second transaction.
    pub(crate) async fn image_update_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        self.write_image_update_permit(ctx, effect, proposed, None)
            .await
    }

    /// Replace the exact stored permit while the operation still owes the
    /// suspend. The caller observes the provider after reading the prior permit.
    pub(crate) async fn refresh_image_update_suspend_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        prior: &ImageUpdatePermit,
        proposed: &ImageUpdatePermit,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        self.write_image_update_permit(ctx, effect, Some(proposed), Some(prior))
            .await
    }

    async fn write_image_update_permit(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
        refreshing: Option<&ImageUpdatePermit>,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .image_update_permit_in(&mut session, ctx, effect, proposed, refreshing, false)
            .await;
        match result {
            Ok(Confirmed::Applied(Some(permit))) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(Some(permit))),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => {
                    // A subsequent read can confirm the persisted permit. The
                    // uncertain writer has no authority to dispatch it.
                    Err(unavailable(error))
                }
            },
            other => {
                session.abort_guarded().await.map_err(unavailable)?;
                other.map_err(|error| match error {
                    ApplyError::Domain(error) => error,
                    ApplyError::Driver(error) => unavailable(error),
                })
            }
        }
    }

    async fn image_update_permit_in(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
        proposed: Option<&ImageUpdatePermit>,
        refreshing: Option<&ImageUpdatePermit>,
        for_rollback: bool,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, ApplyError> {
        let route = effect.route();
        if !route.row_access_allowed(ctx.lease.op_kind, ctx.lease.phase, for_rollback) {
            return Ok(Confirmed::Superseded);
        }
        let id = ctx.resource_id();
        match check_fence(&self.sandboxes, session, id, ctx.lease.op_fence)
            .await
            .map_err(guarded)?
        {
            FenceCheck::Current => (),
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        }
        let predicate = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = self
            .sandboxes
            .find_one(predicate.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        let target = read_target(&row, ctx).map_err(ApplyError::Domain)?;
        let sandbox = super::read_sandbox(&row).map_err(ApplyError::Domain)?;
        let rollback = read_rollback(&row, &target, &sandbox)?;
        let mut predicate = predicate;
        if let Some(deadline) = route.enforced_deadline(
            ctx.lease.deadline_at_ms,
            rollback.as_ref().map(|leg| leg.deadline_at_ms),
            for_rollback,
        ) {
            let within_deadline = doc! {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}};
            predicate = doc! {"$and": [predicate, within_deadline]};
            if self
                .sandboxes
                .find_one(predicate.clone())
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
                .is_none()
            {
                return Ok(Confirmed::Superseded);
            }
        }
        let field = route.field;
        let stored = read_permit(&row, effect)?;
        validate_permit(
            ctx,
            &sandbox,
            &target,
            rollback.as_ref(),
            effect,
            stored.as_ref().or(proposed),
        )?;
        let mut condition = Document::new();
        match (stored, refreshing) {
            (Some(permit), None) => {
                return Ok(if replay_stored_permit(proposed.map(|candidate| candidate == &permit)) {
                    Confirmed::Replayed(Some(permit))
                } else {
                    Confirmed::Superseded
                });
            }
            (None, None) => {
                condition.insert(field, doc! {"$exists": false});
            }
            (Some(stored), Some(prior)) if &stored == prior => {
                let candidate = proposed.ok_or_else(conflict)?;
                let recovery = sandbox.lifecycle.unpublished_recovery.as_ref().map(|recovery| {
                    (
                        recovery.proof.boot_id.is_some(),
                        recovery.quiescence.is_some(),
                    )
                });
                let Some(later) = effect.refresh_fields(sandbox.runtime.is_some(), recovery) else {
                    return Ok(Confirmed::Superseded);
                };
                let Some(later) = later.without_later_steps(
                    row.contains_key(later.first),
                    row.contains_key(later.second),
                ) else {
                    return Ok(Confirmed::Superseded);
                };
                validate_permit(
                    ctx,
                    &sandbox,
                    &target,
                    rollback.as_ref(),
                    effect,
                    Some(candidate),
                )?;
                if candidate == prior {
                    return Ok(Confirmed::Replayed(Some(stored)));
                }
                condition.insert("$expr", doc! {"$eq": [
                    format!("${field}"),
                    {"$literal": row.get_document(field).map_err(|error| corrupt(error.to_string()))?},
                ]});
                for field in [later.first, later.second] {
                    condition.insert(field, doc! {"$exists": false});
                }
            }
            _ => return Ok(Confirmed::Superseded),
        }
        let Some(permit) = proposed else {
            return Ok(Confirmed::Replayed(None));
        };
        let mut update = Document::new();
        update.insert(
            field,
            bson::serialize_to_document(permit).map_err(|error| corrupt(error.to_string()))?,
        );
        let outcome = transition_with_fence_where(
            &self.sandboxes,
            session,
            id,
            ctx.lease.op_fence,
            "rotating",
            doc! { "$and": [predicate, condition] },
            doc! { "$set": update },
        )
        .await
        .map_err(guarded)?;
        Ok(match outcome {
            TransitionOutcome::Applied => Confirmed::Applied(Some(permit.clone())),
            TransitionOutcome::StaleFence => Confirmed::StaleFence,
            TransitionOutcome::Superseded => Confirmed::Superseded,
        })
    }
}

pub(super) fn read_permit(
    row: &Document,
    effect: ImageUpdateEffect,
) -> Result<Option<ImageUpdatePermit>, ApplyError> {
    row.get(effect.field())
        .map(|value| {
            bson::deserialize_from_bson(value.clone()).map_err(|error| corrupt(error.to_string()))
        })
        .transpose()
}

pub(super) fn validate_permit(
    ctx: &OperationContext,
    sandbox: &layer2_core::sandbox::Sandbox,
    target: &ImageUpdateTarget,
    rollback: Option<&ImageUpdateRollback>,
    effect: ImageUpdateEffect,
    permit: Option<&ImageUpdatePermit>,
) -> Result<(), ApplyError> {
    let generation = match effect.generation_source() {
        PermitGeneration::Original => target.original_provider_generation(sandbox)?,
        PermitGeneration::Target => target.generation,
        PermitGeneration::StoppedTarget => {
            rollback
                .ok_or_else(conflict)?
                .target_finality
                .suspended_generation
        }
        PermitGeneration::Anchor => rollback.ok_or_else(conflict)?.generation,
    };
    let uid = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .map(|authority| authority.sandbox_uid.as_str())
        .ok_or_else(conflict)?;
    let Some(permit) = permit else {
        return Ok(());
    };
    let key = ctx.keys().supervisor_operation_key(effect.key());
    let transition = &permit.transition;
    let source = transition_predecessor(
        TransitionIdentity {
            operation: key.as_str(),
            action: effect.action(),
            runtime: &target.original.runtime_id,
            generation,
            uid,
        },
        transition_identity(transition),
        &transition.resource_version,
        permit.predecessor.as_ref(),
    )
    .map_err(|()| conflict())?;
    let Some(source) = source else {
        return Ok(());
    };
    let identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(conflict)?
        .identity()
        .map_err(|error| corrupt(error.to_string()))?;
    if !predecessor_matches(
        PredecessorIdentity {
            uid,
            version: &transition.resource_version,
            generation,
            home: &identity,
        },
        PredecessorIdentity {
            uid: &source.uid,
            version: &source.resource_version,
            generation: source.generation,
            home: &source.home_identity,
        },
        &source.image,
        target.generation,
        &target.target_image,
        &target.original.runtime_version,
    ) {
        return Err(conflict());
    }
    Ok(())
}

pub(super) fn reset_permits() -> Document {
    use ImageUpdateEffect::*;
    [
        SuspendOriginal,
        SuspendRollbackSource,
        StartTarget,
        SuspendTarget,
        StartAnchor,
        SuspendAnchor,
    ]
    .into_iter()
    .map(|effect| (effect.field().to_owned(), bson::Bson::String(String::new())))
    .collect()
}

pub(super) fn read_rollback(
    row: &Document,
    target: &ImageUpdateTarget,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> Result<Option<ImageUpdateRollback>, ApplyError> {
    row.get("op_image_update_rollback")
        .map(|value| {
            let leg = bson::deserialize_from_bson::<ImageUpdateRollback>(value.clone())
                .map_err(|error| corrupt(error.to_string()))?;
            if !rollback_reservation_valid(target.generation, leg.generation, leg.deadline_at_ms)
                || !leg
                    .target_finality
                    .matches(target, target.original_provider_generation(sandbox)?)
                || !closed_target_launch_matches(row, &leg.target_finality.closed_launch)?
            {
                return Err(corrupt("invalid image rollback reservation".into()));
            }
            Ok(leg)
        })
        .transpose()
}

fn transition_identity(permit: &RuntimeTransitionPermit) -> TransitionIdentity<'_> {
    TransitionIdentity {
        operation: &permit.operation_id,
        action: permit.action,
        runtime: &permit.runtime.0,
        generation: permit.generation,
        uid: &permit.controller_uid,
    }
}

pub(super) fn closed_launch_observation(permit: &RuntimeTransitionPermit) -> ClosedLaunch<'_> {
    ClosedLaunch {
        identity: transition_identity(permit),
        version: &permit.resource_version,
    }
}

pub(super) fn closed_target_launch_matches(
    row: &Document,
    closed_launch: &Option<RuntimeTransitionPermit>,
) -> Result<bool, ApplyError> {
    let recorded = row
        .get(ImageUpdateEffect::StartTarget.field())
        .map(|value| {
            bson::deserialize_from_bson::<ImageUpdatePermit>(value.clone())
                .map(|permit| permit.transition)
                .map_err(|error| corrupt(error.to_string()))
        })
        .transpose()?;
    Ok(closed_launch_matches(
        recorded.as_ref().map(closed_launch_observation),
        closed_launch.as_ref().map(closed_launch_observation),
    ))
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
