use super::permits::{read_permit, read_rollback, validate_permit, ImageUpdateEffect};
use super::{
    conflict, corrupt, guarded, read_sandbox, read_target, ApplyError, ImageUpdateRollback,
    ImageUpdateTarget,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::settlement_rules::{
    settled_commit, staged_write, SettledCommit, StagedWrite,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    dispatch_replay, dispatch_write, image_directories_match, image_directory_source,
    image_dispatch_match, image_leg, image_participant, image_participant_row, image_worktree,
    unlaunched_image_source, DispatchWrite, ImageDirectory, ImageDirectorySource, ImageDispatch,
    ImageLeg, ImageParticipant, UnlaunchedEvidence,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS};
use layer2_core::sandbox::{Agent, Sandbox, Worktree};
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use mongodb::bson::{self, doc};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

mod validation;
use validation::{dispatch_phase_matches, validate_dispatch};

pub(super) const TARGET_DISPATCH: &str = "op_image_update_target_dispatch";
pub(super) const ANCHOR_DISPATCH: &str = "op_image_update_anchor_dispatch";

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

// formal: no decision — Supply the complete receiver, digest and ordered directory comparison to cma_operation_runner::fenced_timeout::image_update_rules::image_dispatch_match.
pub(super) fn dispatch_matches(
    stored: &ImageUpdateBatchDispatch,
    used: Option<&ImageUpdateBatchDispatch>,
) -> bool {
    // formal: no decision — Borrow the actual six receiver and dispatch fields.
    fn view(dispatch: &ImageUpdateBatchDispatch) -> ImageDispatch<'_> {
        ImageDispatch {
            runtime: &dispatch.runtime_id,
            sandbox: &dispatch.receiver.sandbox_id,
            generation: dispatch.receiver.generation,
            home: &dispatch.receiver.home_identity,
            boot: &dispatch.receiver.boot_id,
            digest: &dispatch.payload_sha256,
        }
    }
    let same_directories =
        used.is_some_and(|batch| directories_match(&stored.tombstones, &batch.tombstones));
    image_dispatch_match(view(stored), used.map(view), same_directories)
}

// formal: no decision — Borrow every directory coordinate for cma_operation_runner::fenced_timeout::image_update_rules::image_directories_match.
pub(super) fn directories_match(
    acknowledged: &[RetainedDirectoryTombstone],
    dispatched: &[RetainedDirectoryTombstone],
) -> bool {
    // formal: no decision — Borrow the stored Home, incarnation and path in their original order.
    fn view(list: &[RetainedDirectoryTombstone]) -> Vec<ImageDirectory<'_>> {
        list.iter()
            .map(|row| ImageDirectory {
                home: &row.home_identity,
                incarnation: &row.incarnation_id,
                path: &row.path,
            })
            .collect::<Vec<_>>()
    }
    image_directories_match(&view(acknowledged), &view(dispatched))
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
        if image_leg(ctx.lease.op_kind, ctx.lease.phase).is_none() {
            return Err(SandboxStoreError::Conflict);
        }
        let predicate = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        self.sandboxes
            .find_one(predicate)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .map(|row| {
                let target = read_target(&row, ctx)?;
                Ok((read_sandbox(&row)?, target))
            })
            .transpose()
    }

    /// Qualify the replacement boot under the current attempt and admitted
    /// launch in one majority read. Receiver liveness is established separately.
    // formal: blocked — Read the dispatch and launch permit on the admitted image leg. | Majority read, BSON and receiver projection | Use image_leg to select the original dispatch field, permit and cutoff before validating the actual row. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::executing_image_update_refuses_rollback_evidence_in_both_provider_reads
    pub(crate) async fn read_image_update_receiver_dispatch(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateBatchDispatch>, SandboxStoreError> {
        let Some(leg) = image_leg(ctx.lease.op_kind, ctx.lease.phase) else {
            return Ok(None);
        };
        let (field, effect, deadline) = match &leg {
            ImageLeg::Target => (
                TARGET_DISPATCH,
                ImageUpdateEffect::StartTarget,
                bson::Bson::Int64(ctx.lease.deadline_at_ms),
            ),
            ImageLeg::Anchor => (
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
        let target = read_target(&row, ctx)?;
        let sandbox = read_sandbox(&row)?;
        let rollback = read_rollback(&row, &target, &sandbox).map_err(store_error)?;
        let generation = match leg {
            ImageLeg::Target => target.generation,
            ImageLeg::Anchor => {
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
        let Some(leg) = image_leg(ctx.lease.op_kind, ctx.lease.phase) else {
            return Ok(None);
        };
        let (effect, dispatch) = match &leg {
            ImageLeg::Target => (ImageUpdateEffect::StartTarget, TARGET_DISPATCH),
            ImageLeg::Anchor => (ImageUpdateEffect::StartAnchor, ANCHOR_DISPATCH),
        };
        let phase = sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let permit = effect.field();
        let mut filter = doc! {
            "$and": [phase, {permit: {"$exists": false}, dispatch: {"$exists": false}}],
        };
        if matches!(leg, ImageLeg::Target) {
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
        let target = read_target(&row, ctx)?;
        let sandbox = read_sandbox(&row)?;
        let rollback = read_rollback(&row, &target, &sandbox).map_err(store_error)?;
        if !unlaunched_image_source(
            ctx.lease.phase,
            UnlaunchedEvidence {
                target_launch: row.contains_key(ImageUpdateEffect::StartTarget.field()),
                target_dispatch: row.contains_key(TARGET_DISPATCH),
                closed_launch: rollback
                    .as_ref()
                    .is_some_and(|leg| leg.target_finality.closed_launch.is_some()),
            },
        ) {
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
        if image_leg(ctx.lease.op_kind, ctx.lease.phase).is_none() {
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

    // formal: blocked — Collect the paused participants under the current lease. | MongoDB cursor and Agent and Worktree decoding | Select the pinned directory list with image_directory_source, then use image_participant_row, image_participant and image_worktree on the actual cursor. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_dispatch_reuses_only_its_original_directory_obligations
    async fn read_image_update_participants_in(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
    ) -> Result<Option<ImageUpdateParticipants>, ApplyError> {
        let Some(leg) = image_leg(ctx.lease.op_kind, ctx.lease.phase) else {
            return Ok(None);
        };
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
        let field = match leg {
            ImageLeg::Target => TARGET_DISPATCH,
            ImageLeg::Anchor => ANCHOR_DISPATCH,
        };
        let stored = read_batch_dispatch(&row, field)
            .map(|dispatch| dispatch.map(|dispatch| dispatch.tombstones));
        let tombstones = match image_directory_source(stored)? {
            ImageDirectorySource::Replay(pinned) => pinned,
            ImageDirectorySource::ReadPending => {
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
            let row = image_participant_row(slots.len(), MAX_SANDBOX_LIFECYCLE_AGENTS, row)
                .ok_or_else(conflict)?
                .map_err(ApplyError::Driver)?;
            let agent = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
            if !image_participant(
                sandbox.owner.as_str(),
                sandbox.id.as_str(),
                ImageParticipant {
                    owner: agent.owner.as_str(),
                    sandbox: agent.sandbox_id.as_str(),
                    status: agent.status,
                    active_turn: agent.conversation.active_turn.is_some(),
                    turn_timeout: agent.conversation.turn_timeout.is_some(),
                },
            ) {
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
            if !image_worktree(
                worktree.status,
                worktree.agent_id.as_ref().map(|id| id.as_str()),
                agent.id.as_str(),
            ) {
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
        let staged = self
            .stage_image_update_batch_dispatch(&mut session, ctx, dispatch)
            .await;
        match staged_write(staged) {
            StagedWrite::Commit(()) => match settled_commit(commit_transaction(&mut session).await)
            {
                SettledCommit::Applied => Ok(Confirmed::Applied(())),
                SettledCommit::ReadBack(error) | SettledCommit::Unavailable(error) => {
                    Err(unavailable(error))
                }
            },
            StagedWrite::Abort(result) => {
                session.abort_guarded().await.map_err(unavailable)?;
                result.map_err(store_error)
            }
        }
    }

    // formal: blocked — Pin the exact dispatch or verify its replay before the cutoff. | MongoDB server clock and transactional write | Select the exact stored batch with dispatch_write and pass the live predicate result or driver failure to dispatch_replay. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_anchor_dispatch_requires_a_boot_distinct_from_both_predecessors
    async fn stage_image_update_batch_dispatch(
        &self,
        session: &mut ClientSession,
        ctx: &OperationContext,
        dispatch: &ImageUpdateBatchDispatch,
    ) -> Result<Confirmed<()>, ApplyError> {
        let Some(leg) = image_leg(ctx.lease.op_kind, ctx.lease.phase) else {
            return Ok(Confirmed::Superseded);
        };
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
        let target = read_target(&row, ctx).map_err(ApplyError::Domain)?;
        let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let (field, generation, deadline) = match leg {
            ImageLeg::Target => (TARGET_DISPATCH, target.generation, ctx.lease.deadline_at_ms),
            ImageLeg::Anchor => {
                let leg =
                    super::permits::read_rollback(&row, &target, &sandbox)?.ok_or_else(conflict)?;
                (ANCHOR_DISPATCH, leg.generation, leg.deadline_at_ms)
            }
        };
        validate_dispatch(ctx, &row, &sandbox, &target, generation, dispatch)?;
        let within_deadline = doc! {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}};
        let predicate = doc! {"$and": [predicate, within_deadline]};
        let stored = read_batch_dispatch(&row, field)?;
        let dispatch = match dispatch_write(
            dispatch,
            stored
                .as_ref()
                .map(|stored| dispatch_matches(stored, Some(dispatch))),
        ) {
            DispatchWrite::Superseded => return Ok(Confirmed::Superseded),
            DispatchWrite::CheckDeadline => {
                let live = self
                    .sandboxes
                    .find_one(predicate)
                    .projection(doc! {"_id": 1})
                    .session(&mut *session)
                    .await
                    .map(|row| row.is_some());
                return dispatch_replay(live).map_err(ApplyError::Driver);
            }
            DispatchWrite::Insert(dispatch) => dispatch,
        };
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
