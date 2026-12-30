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
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::{
    RetainedStartupPolicyPredecessor, RuntimeTransitionAction, RuntimeTransitionPermit,
};
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdatePermit {
    pub(crate) transition: RuntimeTransitionPermit,
    pub(crate) predecessor: Option<RetainedStartupPolicyPredecessor>,
}

#[derive(Clone, Copy)]
pub(crate) enum ImageUpdateEffect {
    SuspendOriginal,
    SuspendRollbackSource,
    StartTarget,
    SuspendTarget,
    StartAnchor,
    SuspendAnchor,
}

impl ImageUpdateEffect {
    pub(crate) const fn action(self) -> RuntimeTransitionAction {
        match self {
            Self::SuspendOriginal
            | Self::SuspendRollbackSource
            | Self::SuspendTarget
            | Self::SuspendAnchor => RuntimeTransitionAction::Suspend,
            Self::StartTarget | Self::StartAnchor => RuntimeTransitionAction::Resume,
        }
    }

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::SuspendOriginal => "update.suspend_original",
            Self::SuspendRollbackSource => "update.rollback_suspend_source",
            Self::StartTarget => "update.start_target",
            Self::SuspendTarget => "update.suspend_target",
            Self::StartAnchor => "update.start_anchor",
            Self::SuspendAnchor => "update.suspend_anchor",
        }
    }

    pub(super) fn field(self) -> &'static str {
        match self {
            Self::SuspendOriginal => "op_image_update_suspend_original",
            Self::SuspendRollbackSource => "op_image_update_suspend_rollback_source",
            Self::StartTarget => "op_image_update_start_target",
            Self::SuspendTarget => "op_image_update_suspend_target",
            Self::StartAnchor => "op_image_update_start_anchor",
            Self::SuspendAnchor => "op_image_update_suspend_anchor",
        }
    }

    fn phase(self) -> OpExecPhase {
        match self {
            Self::SuspendOriginal | Self::StartTarget => OpExecPhase::Executing,
            Self::SuspendRollbackSource
            | Self::SuspendTarget
            | Self::StartAnchor
            | Self::SuspendAnchor => OpExecPhase::FencingRollback,
        }
    }

    fn deadline(
        self,
        ctx: &OperationContext,
        rollback: Option<&ImageUpdateRollback>,
    ) -> Option<i64> {
        match self {
            Self::SuspendOriginal | Self::StartTarget => Some(ctx.lease.deadline_at_ms),
            Self::StartAnchor => rollback.map(|leg| leg.deadline_at_ms),
            Self::SuspendRollbackSource | Self::SuspendTarget | Self::SuspendAnchor => None,
        }
    }
}

impl MongoSandboxStore {
    /// Read a prior launch permit for physical fencing in R2. The caller
    /// can use this only to close dispatch, including after expiry.
    pub(crate) async fn image_update_launch_permit_for_rollback(
        &self,
        ctx: &OperationContext,
        effect: ImageUpdateEffect,
    ) -> Result<Confirmed<Option<ImageUpdatePermit>>, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::FencingRollback
            || !matches!(
                effect,
                ImageUpdateEffect::StartTarget | ImageUpdateEffect::StartAnchor
            )
        {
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
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || (!for_rollback && ctx.lease.phase != effect.phase())
        {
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
        if let Some(deadline) = effect
            .deadline(ctx, rollback.as_ref())
            .filter(|_| !for_rollback)
        {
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
        let field = effect.field();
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
                return Ok(if proposed.is_none_or(|candidate| candidate == &permit) {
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
                let later_fields = match effect {
                    ImageUpdateEffect::SuspendTarget => [
                        "op_image_update_rollback",
                        ImageUpdateEffect::StartAnchor.field(),
                    ],
                    ImageUpdateEffect::SuspendOriginal
                    | ImageUpdateEffect::SuspendRollbackSource
                        if sandbox.runtime.is_none()
                            && sandbox.lifecycle.unpublished_recovery.as_ref().is_some_and(
                                |recovery| {
                                    recovery.proof.boot_id.is_none()
                                        && recovery.quiescence.is_some()
                                },
                            ) =>
                    {
                        [
                            ImageUpdateEffect::StartTarget.field(),
                            ImageUpdateEffect::StartAnchor.field(),
                        ]
                    }
                    _ => return Ok(Confirmed::Superseded),
                };
                if later_fields.iter().any(|field| row.contains_key(*field)) {
                    return Ok(Confirmed::Superseded);
                }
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
                for field in later_fields {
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
    let generation = match effect {
        ImageUpdateEffect::SuspendOriginal
        | ImageUpdateEffect::SuspendRollbackSource
        | ImageUpdateEffect::StartTarget => target.original_provider_generation(sandbox)?,
        ImageUpdateEffect::SuspendTarget => target.generation,
        ImageUpdateEffect::StartAnchor => {
            rollback
                .ok_or_else(conflict)?
                .target_finality
                .suspended_generation
        }
        ImageUpdateEffect::SuspendAnchor => rollback.ok_or_else(conflict)?.generation,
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
    if transition.operation_id != key.as_str()
        || transition.action != effect.action()
        || transition.runtime.0 != target.original.runtime_id
        || transition.generation != generation
        || transition.controller_uid != uid
        || transition.resource_version.is_empty()
    {
        return Err(conflict());
    }
    match (&permit.predecessor, effect.action()) {
        (None, RuntimeTransitionAction::Suspend) => Ok(()),
        (Some(source), RuntimeTransitionAction::Resume) => {
            let identity = sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .ok_or_else(conflict)?
                .identity()
                .map_err(|error| corrupt(error.to_string()))?;
            let image = if generation == target.generation {
                &target.target_image
            } else {
                &target.original.runtime_version
            };
            if source.uid != uid
                || source.resource_version != transition.resource_version
                || source.generation != generation
                || source.home_identity != identity
                || &source.image != image
            {
                return Err(conflict());
            }
            Ok(())
        }
        _ => Err(conflict()),
    }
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
            if Some(leg.generation) != target.generation.checked_add(1)
                || leg.deadline_at_ms <= 0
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
    Ok(recorded == *closed_launch)
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
