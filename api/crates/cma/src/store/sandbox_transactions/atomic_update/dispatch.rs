use super::{
    conflict, corrupt, guarded, read_sandbox, read_target, ApplyError, ImageUpdateEffect,
    ImageUpdateRollback, ImageUpdateRows, ImageUpdateTarget,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_core_store::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::sandbox_transactions::image_update_permits::{
    read_permit, read_rollback, validate_permit,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, Worktree, WorktreeStatus};
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use mongodb::bson::{self, doc};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

mod validation;
use validation::{dispatch_phase_matches, validate_dispatch};

pub(super) use cma_core_store::sandbox_transactions::recovery_pause::{
    ANCHOR_DISPATCH, TARGET_DISPATCH,
};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageUpdateBatchDispatch {
    pub(crate) runtime_id: String,
    pub(crate) receiver: RuntimeIdentity,
    pub(crate) payload_sha256: String,
    pub(crate) tombstones: Vec<RetainedDirectoryTombstone>,
}

pub(crate) struct ImageUpdateParticipants {
    /// The majority-read custody, including any renewal since admission.
    pub(crate) lease: ActiveOpLease,
    pub(crate) slots: Vec<(Agent, Worktree)>,
    pub(crate) tombstones: Vec<RetainedDirectoryTombstone>,
}

pub(super) fn read_batch_dispatch(
    row: &bson::Document,
    field: &str,
) -> Result<Option<ImageUpdateBatchDispatch>, ApplyError> {
    row.get(field)
        .map(|value| {
            bson::deserialize_from_bson(value.clone()).map_err(|error| corrupt(error.to_string()))
        })
        .transpose()
}

impl MongoSandboxStore {
    pub(crate) async fn read_image_update_target(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(Sandbox, ImageUpdateTarget)>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage {
            return Err(SandboxStoreError::Conflict);
        }
        let predicate = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        self.sandboxes
            .find_one(predicate)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .map(|row| {
                let target = read_target(&ImageUpdateRows, &row, ctx)?;
                Ok((read_sandbox(&row)?, target))
            })
            .transpose()
    }

    /// Qualify the replacement boot under the current attempt and admitted
    /// launch in one majority read. Receiver liveness is established separately.
    pub(crate) async fn read_image_update_receiver_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateBatchDispatch>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage {
            return Ok(None);
        }
        let (field, effect, deadline) = match ctx.lease.phase {
            OpExecPhase::Executing => (
                TARGET_DISPATCH,
                ImageUpdateEffect::StartTarget,
                bson::Bson::Int64(ctx.lease.deadline_at_ms),
            ),
            OpExecPhase::FencingRollback => (
                ANCHOR_DISPATCH,
                ImageUpdateEffect::StartAnchor,
                bson::Bson::String("$op_image_update_rollback.deadline_at_ms".into()),
            ),
        };
        let phase = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let permit_field = effect.field();
        let Some(row) = self
            .sandboxes
            .find_one(doc! {
                "$and": [
                    phase,
                    {field: {"$exists": true}, permit_field: {"$exists": true}},
                    {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}},
                ],
            })
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        if !dispatch_phase_matches(ctx.lease.phase, &row) {
            return Ok(None);
        }
        let target = read_target(&ImageUpdateRows, &row, ctx)?;
        let sandbox = read_sandbox(&row)?;
        let rollback = read_rollback(&row, &target, &sandbox).map_err(store_error)?;
        let generation = match ctx.lease.phase {
            OpExecPhase::Executing => target.generation,
            OpExecPhase::FencingRollback => {
                rollback
                    .as_ref()
                    .ok_or(SandboxStoreError::Conflict)?
                    .generation
            }
        };
        let Some(dispatch) = read_batch_dispatch(&row, field).map_err(store_error)? else {
            return Ok(None);
        };
        let Some(permit) = read_permit(&row, effect).map_err(store_error)? else {
            return Ok(None);
        };
        validate_permit(
            ctx,
            &sandbox,
            &target,
            rollback.as_ref(),
            effect,
            Some(&permit),
        )
        .map_err(store_error)?;
        validate_dispatch(ctx, &row, &sandbox, &target, generation, &dispatch)
            .map_err(store_error)?;
        Ok(Some(dispatch))
    }

    /// Read before qualifying a stopped source or entering unpublished
    /// provider work. A stored launch takes precedence for replay.
    pub(crate) async fn read_image_update_unlaunched_source(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(Sandbox, ImageUpdateTarget, Option<ImageUpdateRollback>)>, SandboxStoreError>
    {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage {
            return Ok(None);
        }
        let (effect, dispatch) = match ctx.lease.phase {
            OpExecPhase::Executing => (ImageUpdateEffect::StartTarget, TARGET_DISPATCH),
            OpExecPhase::FencingRollback => (ImageUpdateEffect::StartAnchor, ANCHOR_DISPATCH),
        };
        let phase = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let permit = effect.field();
        let mut filter = doc! {
            "$and": [phase, {permit: {"$exists": false}, dispatch: {"$exists": false}}],
        };
        if ctx.lease.phase == OpExecPhase::Executing {
            filter.insert(
                "$expr",
                doc! {"$lt": [{"$toLong": "$$NOW"}, ctx.lease.deadline_at_ms]},
            );
        }
        let Some(row) = self
            .sandboxes
            .find_one(filter)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        if !dispatch_phase_matches(ctx.lease.phase, &row) {
            return Ok(None);
        }
        let target = read_target(&ImageUpdateRows, &row, ctx)?;
        let sandbox = read_sandbox(&row)?;
        let rollback = read_rollback(&row, &target, &sandbox).map_err(store_error)?;
        if ctx.lease.phase == OpExecPhase::FencingRollback
            && rollback
                .as_ref()
                .is_none_or(|leg| leg.target_finality.closed_launch.is_none())
            && (row.contains_key(ImageUpdateEffect::StartTarget.field())
                || row.contains_key(TARGET_DISPATCH))
        {
            return Ok(None);
        }
        Ok(Some((sandbox, target, rollback)))
    }

    /// Majority-read the live Op 8 custody behind the server's own `$$NOW`
    /// lease guard. Renewal may have extended it after any earlier snapshot.
    pub(crate) async fn read_image_update_live_lease(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage {
            return Ok(None);
        }
        let predicate = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let Some(row) = self
            .sandboxes
            .find_one(predicate)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        Ok(read_sandbox(&row)?.operation_lease().cloned())
    }

    pub(crate) async fn read_image_update_participants(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateParticipants>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .read_image_update_participants_in(ctx, &mut session)
            .await;
        session.abort_guarded().await.map_err(unavailable)?;
        result.map_err(store_error)
    }

    async fn read_image_update_participants_in(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
    ) -> Result<Option<ImageUpdateParticipants>, ApplyError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage {
            return Ok(None);
        }
        let predicate = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = self
            .sandboxes
            .find_one(predicate)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let lease = sandbox
            .operation_lease()
            .filter(|lease| lease.renews(&ctx.lease))
            .cloned()
            .ok_or_else(conflict)?;
        let field = match ctx.lease.phase {
            OpExecPhase::Executing => TARGET_DISPATCH,
            OpExecPhase::FencingRollback => ANCHOR_DISPATCH,
        };
        let tombstones = match read_batch_dispatch(&row, field)? {
            Some(dispatch) => dispatch.tombstones,
            None => {
                self.read_retained_reopen_tombstones(session, &sandbox, ctx.lease.op_fence)
                    .await?
            }
        };
        let mut rows = self
            .agents
            .find(doc! {"sandbox_id": ctx.resource_id(), "status": "paused"})
            .sort(doc! {"_id": 1})
            .limit(MAX_SANDBOX_LIFECYCLE_AGENTS as i64 + 1)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut slots = Vec::new();
        while let Some(row) = rows.next(&mut *session).await {
            if slots.len() == MAX_SANDBOX_LIFECYCLE_AGENTS {
                return Err(conflict());
            }
            let agent = crate::store::agents::read_agent(&row.map_err(ApplyError::Driver)?)
                .map_err(ApplyError::Domain)?;
            if agent.status != AgentStatus::Paused
                || agent.owner != sandbox.owner
                || agent.sandbox_id != sandbox.id
                || agent.conversation.active_turn.is_some()
                || agent.conversation.turn_timeout.is_some()
            {
                return Err(conflict());
            }
            let row = self
                .worktrees
                .find_one(doc! {
                    "_id": agent.worktree_id.as_str(),
                    "sandbox_id": ctx.resource_id(),
                    "workspace_id": agent.workspace_id.as_str(),
                    "owner": sandbox.owner.as_str(),
                    "status": "ready",
                })
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
                .ok_or_else(conflict)?;
            let worktree =
                crate::store::worktrees::read_worktree(&row).map_err(ApplyError::Domain)?;
            if worktree.status != WorktreeStatus::Ready
                || worktree.agent_id.as_ref() != Some(&agent.id)
            {
                return Err(conflict());
            }
            slots.push((agent, worktree));
        }
        Ok(Some(ImageUpdateParticipants {
            lease,
            slots,
            tombstones,
        }))
    }

    /// Pin the exact receiver and reopen payload. Retry the same batch across
    /// custody handoff, and reject dispatch after this leg's deadline.
    pub(crate) async fn confirm_image_update_batch_dispatch(
        &self,
        ctx: &OperationContext,
        dispatch: &ImageUpdateBatchDispatch,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        match self
            .stage_image_update_batch_dispatch(&mut session, ctx, dispatch)
            .await
        {
            Ok(Confirmed::Applied(())) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(())),
                CommitOutcome::Unknown(error)
                | CommitOutcome::Retry(error)
                | CommitOutcome::Failed(error) => Err(unavailable(error)),
            },
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                result.map_err(store_error)
            }
        }
    }

    async fn stage_image_update_batch_dispatch(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        dispatch: &ImageUpdateBatchDispatch,
    ) -> Result<Confirmed<()>, ApplyError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage {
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
        if !dispatch_phase_matches(ctx.lease.phase, &row) {
            return Ok(Confirmed::Superseded);
        }
        let target = read_target(&ImageUpdateRows, &row, ctx).map_err(ApplyError::Domain)?;
        let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let (field, generation, deadline) = match ctx.lease.phase {
            OpExecPhase::Executing => {
                (TARGET_DISPATCH, target.generation, ctx.lease.deadline_at_ms)
            }
            OpExecPhase::FencingRollback => {
                let leg = read_rollback(&row, &target, &sandbox)?.ok_or_else(conflict)?;
                (ANCHOR_DISPATCH, leg.generation, leg.deadline_at_ms)
            }
        };
        validate_dispatch(ctx, &row, &sandbox, &target, generation, dispatch)?;
        let within_deadline = doc! {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}};
        let predicate = doc! {"$and": [predicate, within_deadline]};
        if let Some(stored) = read_batch_dispatch(&row, field)? {
            return if &stored == dispatch
                && self
                    .sandboxes
                    .find_one(predicate)
                    .projection(doc! {"_id": 1})
                    .session(&mut *session)
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
            {
                Ok(Confirmed::Replayed(()))
            } else {
                Ok(Confirmed::Superseded)
            };
        }
        let absence = doc! {field: {"$exists": false}};
        let encoded =
            bson::serialize_to_document(dispatch).map_err(|error| corrupt(error.to_string()))?;
        let outcome = transition_with_fence_where(
            &self.sandboxes,
            session,
            id,
            ctx.lease.op_fence,
            "rotating",
            doc! {"$and": [predicate, absence]},
            doc! {"$set": {field: encoded}},
        )
        .await
        .map_err(guarded)?;
        Ok(match outcome {
            TransitionOutcome::Applied => Confirmed::Applied(()),
            TransitionOutcome::StaleFence => Confirmed::StaleFence,
            TransitionOutcome::Superseded => Confirmed::Superseded,
        })
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn store_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}
