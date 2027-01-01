//! Pin the reopened batch of an image update to its exact new receiver.

use super::image_update_batch_rules::{
    batch_slot, leg_open, leg_terms, participant_admitted, record_step, source_deadline,
    source_unlaunched, updates_image, LegTerms, RecordStep,
};
use super::image_update_permits::{
    before_deadline, decoded, finish_image_update_write, read_permit, read_rollback, read_target,
    validate_permit, ImageUpdateRecords, ImageUpdateRollback, ImageUpdateTarget,
};
use super::operation_completion_rules::terminal_replay;
use super::operation_phase_rules::{confirmed_transition, fence_refusal};
use super::phase_write::{store_error, unavailable};
use super::{conflict, corrupt, ApplyError};
use crate::guarded::{check_fence, transition_with_fence_where};
use crate::retained_provider_readback::revive_readback::RetainedReviveRecords;
use crate::retained_provider_readback::revive_readback_rules::{
    reopen_deletions, retained_custody, revive_slot_ready, ReopenDeletions, RetainedCustody,
};
use crate::retained_revive_agents::rules::{revive_agent_slot_available, PausedAgentLineage};
use crate::retained_revive_agents::{paused_agent_query, CAPACITY};
use crate::transaction_terminal::publication::start_transaction;
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::worktrees::read_worktree;
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, Worktree};
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

mod validation;
pub use validation::validate_dispatch;

/// The batch that one leg sends to its new receiver, stored before the dispatch.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageUpdateBatchDispatch {
    pub runtime_id: String,
    pub receiver: RuntimeIdentity,
    pub payload_sha256: String,
    pub tombstones: Vec<RetainedDirectoryTombstone>,
}

/// One snapshot of everything that an image update reopens.
pub struct ImageUpdateParticipants {
    /// The majority-read custody, including any renewal since admission.
    pub lease: ActiveOpLease,
    pub slots: Vec<(Agent, Worktree)>,
    pub tombstones: Vec<RetainedDirectoryTombstone>,
}

// formal: blocked — Read the stored batch of one leg. | BSON decoder | No choice here. A missing field is no batch. | image_update_batch::a_malformed_batch_is_corrupt
pub fn read_batch_dispatch(
    row: &Document,
    field: &str,
) -> Result<Option<ImageUpdateBatchDispatch>, ApplyError> {
    decoded(row, field)
}

// formal: core — Read the terms of the current leg. | BSON decoder | read_rollback judges the reserved terms before they are used. | sandbox_transactions::image_update_batch_rules::leg_terms
fn read_leg_terms(
    ctx: &OperationContext,
    target: &ImageUpdateTarget,
    reserved: impl FnOnce() -> Result<Option<LegTerms>, ApplyError>,
) -> Result<Option<LegTerms>, ApplyError> {
    let operation = LegTerms {
        generation: target.generation,
        deadline_at_ms: ctx.lease.deadline_at_ms,
    };
    leg_terms(ctx.lease.phase, operation, reserved)
}

impl ImageUpdateRollback {
    // formal: no decision — Copy the reserved generation and deadline.
    fn terms(&self) -> LegTerms {
        LegTerms {
            generation: self.generation,
            deadline_at_ms: self.deadline_at_ms,
        }
    }
}

impl CoreStore {
    // formal: blocked — Read the row that this update still holds. | MongoDB driver | Decided by sandbox_transactions::image_update_batch_rules::updates_image. | image_update_batch::another_operation_reads_no_batch
    pub async fn read_image_update_target<R: ImageUpdateRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
    ) -> Result<Option<(Sandbox, ImageUpdateTarget)>, SandboxStoreError> {
        if !updates_image(ctx.lease.op_kind) {
            return Err(SandboxStoreError::Conflict);
        }
        let held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let Some(row) = self.read_majority(held).await? else {
            return Ok(None);
        };
        let target = read_target(records, &row, ctx)?;
        Ok(Some((records.decode_sandbox(&row)?, target)))
    }

    // formal: blocked — Read one Sandbox row that a majority confirmed. | MongoDB driver | No choice here. | image_update_batch::an_unanswered_batch_is_unavailable
    pub(super) async fn read_majority(
        &self,
        filter: Document,
    ) -> Result<Option<Document>, SandboxStoreError> {
        self.sandboxes()
            .find_one(filter)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)
    }

    /// Qualify the replacement boot under the current attempt and admitted
    /// launch in one majority read. Receiver liveness is established separately.
    // formal: blocked — Return the stored batch only with its launch permit, before its deadline and for its exact receiver. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_batch_rules::updates_image, sandbox_transactions::image_update_batch_rules::batch_slot, sandbox_transactions::image_update_batch_rules::leg_open and sandbox_transactions::image_update_batch_rules::leg_terms. | image_update_batch::another_operation_reads_no_batch
    pub async fn read_image_update_receiver_dispatch<R: ImageUpdateRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateBatchDispatch>, SandboxStoreError> {
        if !updates_image(ctx.lease.op_kind) {
            return Ok(None);
        }
        let held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let Some(row) = self.read_majority(launched_batch(ctx, held)).await? else {
            return Ok(None);
        };
        launched_batch_from_row(records, ctx, &row).map_err(store_error)
    }

    /// Read before qualifying a stopped source or entering unpublished
    /// provider work. A stored launch takes precedence for replay.
    // formal: blocked — Return the source only while this leg has no launch and no batch. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_batch_rules::updates_image, sandbox_transactions::image_update_batch_rules::source_deadline, sandbox_transactions::image_update_batch_rules::leg_open and sandbox_transactions::image_update_batch_rules::source_unlaunched. | image_update_batch::another_operation_reads_no_batch
    pub async fn read_image_update_unlaunched_source<R: ImageUpdateRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
    ) -> Result<Option<(Sandbox, ImageUpdateTarget, Option<ImageUpdateRollback>)>, SandboxStoreError>
    {
        if !updates_image(ctx.lease.op_kind) {
            return Ok(None);
        }
        let held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let Some(row) = self.read_majority(unlaunched_source(ctx, held)).await? else {
            return Ok(None);
        };
        unlaunched_source_from_row(records, ctx, &row).map_err(store_error)
    }

    /// Majority-read the live custody of the update behind the server's own
    /// `$$NOW` lease guard. Renewal may have extended it after any earlier snapshot.
    // formal: blocked — Read the lease of the row that this update still holds. | MongoDB driver | Decided by sandbox_transactions::image_update_batch_rules::updates_image. | image_update_batch::another_operation_reads_no_batch
    pub async fn read_image_update_live_lease<R: ImageUpdateRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        if !updates_image(ctx.lease.op_kind) {
            return Ok(None);
        }
        let held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)?;
        let Some(row) = self.read_majority(held).await? else {
            return Ok(None);
        };
        Ok(records.decode_sandbox(&row)?.operation_lease().cloned())
    }

    // formal: blocked — Read the participants in a transaction that is always aborted. | MongoDB driver | No choice here. The inner read decides. | image_update_batch::an_unanswered_batch_is_unavailable
    pub async fn read_image_update_participants<R: RetainedReviveRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
    ) -> Result<Option<ImageUpdateParticipants>, SandboxStoreError> {
        let client = self.database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let result = self
            .image_update_participants_in(records, ctx, &mut session)
            .await;
        session.abort_guarded().await.map_err(unavailable)?;
        result.map_err(store_error)
    }

    // formal: blocked — Read the held Sandbox, its paused Agents and their worktrees in one snapshot and judge each. | MongoDB driver | Decided by sandbox_transactions::image_update_batch_rules::updates_image, retained_provider_readback::revive_readback_rules::retained_custody, retained_provider_readback::revive_readback_rules::reopen_deletions, retained_revive_agents::rules::revive_agent_slot_available, sandbox_transactions::image_update_batch_rules::participant_admitted and retained_provider_readback::revive_readback_rules::revive_slot_ready. | image_update_batch::another_operation_reads_no_batch
    pub async fn image_update_participants_in<R: RetainedReviveRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
        session: &mut ClientSession,
    ) -> Result<Option<ImageUpdateParticipants>, ApplyError> {
        if !updates_image(ctx.lease.op_kind) {
            return Ok(None);
        }
        let held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = self
            .sandboxes()
            .find_one(held)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let sandbox = records.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        let RetainedCustody::Held(lease) = retained_custody(sandbox.operation_lease(), &ctx.lease)
        else {
            return Err(conflict());
        };
        let stored = read_batch_dispatch(&row, batch_slot(ctx.lease.phase).field)?;
        let tombstones = match reopen_deletions(stored) {
            ReopenDeletions::Dispatched(batch) => batch.tombstones,
            ReopenDeletions::Pending => {
                records
                    .pending_deletions(session, &sandbox, ctx.lease.op_fence)
                    .await?
            }
        };
        let (filter, sort, limit) = paused_agent_query(ctx.resource_id());
        let mut rows = self
            .agents()
            .find(filter)
            .sort(sort)
            .limit(limit)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let worktrees = self.worktree_rows();
        let mut slots = Vec::new();
        while let Some(row) = rows.next(&mut *session).await {
            if !revive_agent_slot_available(slots.len(), CAPACITY) {
                return Err(conflict());
            }
            let row = row.map_err(ApplyError::Driver)?;
            let agent = records.decode_agent(&row).map_err(ApplyError::Domain)?;
            if !participates(&agent, &sandbox) {
                return Err(conflict());
            }
            let row = worktrees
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
            let worktree = read_worktree(&row).map_err(ApplyError::Domain)?;
            if !revive_slot_ready(
                worktree.status,
                worktree.agent_id.as_ref().map(|id| id.as_str()),
                agent.id.as_str(),
            ) {
                return Err(conflict());
            }
            slots.push((agent, worktree));
        }
        Ok(Some(ImageUpdateParticipants {
            lease: lease.clone(),
            slots,
            tombstones,
        }))
    }

    /// Pin the exact receiver and reopen payload. Retry the same batch across
    /// custody handoff, and reject dispatch after this leg's deadline.
    // formal: blocked — Store the batch in one transaction and end every unconfirmed attempt. | MongoDB driver | No choice here. finish_image_update_write decides the commit. | image_update_batch::an_unanswered_batch_is_unavailable
    pub async fn confirm_image_update_batch_dispatch<R: ImageUpdateRecords>(
        &self,
        records: &R,
        ctx: &OperationContext,
        dispatch: &ImageUpdateBatchDispatch,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let client = self.database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .image_update_batch_in(records, &mut session, ctx, dispatch)
            .await;
        finish_image_update_write(&mut session, staged).await
    }

    // formal: blocked — Judge the exact held row inside the open transaction, then store at most one batch. | MongoDB driver and BSON | Decided by sandbox_transactions::image_update_batch_rules::updates_image, sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::image_update_batch_rules::leg_open, sandbox_transactions::image_update_batch_rules::batch_slot, sandbox_transactions::image_update_batch_rules::leg_terms, sandbox_transactions::image_update_batch_rules::record_step, sandbox_transactions::operation_completion_rules::terminal_replay and sandbox_transactions::operation_phase_rules::confirmed_transition. | image_update_batch::another_operation_reads_no_batch
    pub async fn image_update_batch_in<R: ImageUpdateRecords>(
        &self,
        records: &R,
        session: &mut ClientSession,
        ctx: &OperationContext,
        dispatch: &ImageUpdateBatchDispatch,
    ) -> Result<Confirmed<()>, ApplyError> {
        if !updates_image(ctx.lease.op_kind) {
            return Ok(Confirmed::Superseded);
        }
        let sandboxes = self.sandboxes();
        let id = ctx.resource_id();
        let fence = check_fence(&sandboxes, session, id, ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let held = operation_phase_filter("rotating", ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let Some(row) = sandboxes
            .find_one(held.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(Confirmed::Superseded);
        };
        if !leg_open(ctx.lease.phase, |field| row.contains_key(field)) {
            return Ok(Confirmed::Superseded);
        }
        let target = read_target(records, &row, ctx).map_err(ApplyError::Domain)?;
        let sandbox = records.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        let field = batch_slot(ctx.lease.phase).field;
        let terms = read_leg_terms(ctx, &target, || {
            Ok(read_rollback(&row, &target, &sandbox)?.map(|leg| leg.terms()))
        })?
        .ok_or_else(conflict)?;
        validate_dispatch(ctx, &row, &sandbox, &target, terms.generation, dispatch)?;
        let held = before_deadline(held, terms.deadline_at_ms);
        let stored = read_batch_dispatch(&row, field)?;
        match record_step(stored.as_ref(), dispatch, |left, right| left == right) {
            RecordStep::Supersede => Ok(Confirmed::Superseded),
            RecordStep::Confirm => {
                let open = sandboxes
                    .find_one(held)
                    .projection(doc! {"_id": 1})
                    .session(&mut *session)
                    .await
                    .map_err(ApplyError::Driver)?;
                Ok(terminal_replay(open))
            }
            RecordStep::Record => {
                let encoded = bson::serialize_to_document(dispatch).map_err(corrupt)?;
                let outcome = transition_with_fence_where(
                    &sandboxes,
                    session,
                    id,
                    ctx.lease.op_fence,
                    "rotating",
                    doc! {"$and": [held, {field: {"$exists": false}}]},
                    doc! {"$set": {field: encoded}},
                )
                .await?;
                Ok(confirmed_transition(outcome))
            }
        }
    }
}

// formal: core — Judge one Agent of the update by its own Sandbox, owner, status and open turn. | Agent aggregate | The stored turn and its timeout are read unchanged. | sandbox_transactions::image_update_batch_rules::participant_admitted
pub fn participates(agent: &Agent, sandbox: &Sandbox) -> bool {
    let lineage = PausedAgentLineage {
        sandbox_id: agent.sandbox_id.as_str(),
        owner: agent.owner.as_str(),
        status: agent.status.as_str(),
    };
    participant_admitted(
        &lineage,
        agent.conversation.active_turn.as_ref(),
        agent.conversation.turn_timeout.as_ref(),
        sandbox.id.as_str(),
        sandbox.owner.as_str(),
    )
}

// formal: blocked — Ask for the batch and the launch of this leg before its deadline. | BSON | Decided by sandbox_transactions::image_update_batch_rules::batch_slot. | image_update_batch::a_launched_batch_names_its_leg_and_deadline
pub fn launched_batch(ctx: &OperationContext, held: Document) -> Document {
    let slot = batch_slot(ctx.lease.phase);
    let deadline = slot
        .stored_deadline
        .map_or(Bson::Int64(ctx.lease.deadline_at_ms), |field| {
            Bson::String(field.into())
        });
    doc! {"$and": [
        held,
        {slot.field: {"$exists": true}, slot.launch.field(): {"$exists": true}},
        {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}},
    ]}
}

// formal: blocked — Judge the leg, its permit and its receiver before the batch is returned. | BSON decoder | Decided by sandbox_transactions::image_update_batch_rules::leg_open, sandbox_transactions::image_update_batch_rules::batch_slot and sandbox_transactions::image_update_batch_rules::leg_terms. | image_update_batch::a_started_rollback_hides_the_forward_batch
pub fn launched_batch_from_row<R: ImageUpdateRecords>(
    records: &R,
    ctx: &OperationContext,
    row: &Document,
) -> Result<Option<ImageUpdateBatchDispatch>, ApplyError> {
    if !leg_open(ctx.lease.phase, |field| row.contains_key(field)) {
        return Ok(None);
    }
    let slot = batch_slot(ctx.lease.phase);
    let target = read_target(records, row, ctx).map_err(ApplyError::Domain)?;
    let sandbox = records.decode_sandbox(row).map_err(ApplyError::Domain)?;
    let rollback = read_rollback(row, &target, &sandbox)?;
    let terms = read_leg_terms(ctx, &target, || {
        Ok(rollback.as_ref().map(ImageUpdateRollback::terms))
    })?
    .ok_or_else(conflict)?;
    let Some(dispatch) = read_batch_dispatch(row, slot.field)? else {
        return Ok(None);
    };
    let Some(permit) = read_permit(row, slot.launch)? else {
        return Ok(None);
    };
    let permit = Some(&permit);
    validate_permit(
        ctx,
        &sandbox,
        &target,
        rollback.as_ref(),
        slot.launch,
        permit,
    )?;
    validate_dispatch(ctx, row, &sandbox, &target, terms.generation, &dispatch)?;
    Ok(Some(dispatch))
}

// formal: blocked — Ask for the row without a launch and a batch of this leg. | BSON | Decided by sandbox_transactions::image_update_batch_rules::batch_slot and sandbox_transactions::image_update_batch_rules::source_deadline. | image_update_batch::an_unlaunched_source_names_its_leg_and_deadline
pub fn unlaunched_source(ctx: &OperationContext, held: Document) -> Document {
    let slot = batch_slot(ctx.lease.phase);
    let mut filter = doc! {"$and": [
        held,
        {slot.launch.field(): {"$exists": false}, slot.field: {"$exists": false}},
    ]};
    if let Some(deadline) = source_deadline(ctx.lease.phase, ctx.lease.deadline_at_ms) {
        filter.insert("$expr", doc! {"$lt": [{"$toLong": "$$NOW"}, deadline]});
    }
    filter
}

// formal: blocked — Judge the leg and an open launch of the target before the source is returned. | BSON decoder | Decided by sandbox_transactions::image_update_batch_rules::leg_open and sandbox_transactions::image_update_batch_rules::source_unlaunched. | image_update_batch::a_started_target_hides_the_source_of_a_rollback
pub fn unlaunched_source_from_row<R: ImageUpdateRecords>(
    records: &R,
    ctx: &OperationContext,
    row: &Document,
) -> Result<Option<(Sandbox, ImageUpdateTarget, Option<ImageUpdateRollback>)>, ApplyError> {
    let stored = |field: &'static str| row.contains_key(field);
    if !leg_open(ctx.lease.phase, stored) {
        return Ok(None);
    }
    let target = read_target(records, row, ctx).map_err(ApplyError::Domain)?;
    let sandbox = records.decode_sandbox(row).map_err(ApplyError::Domain)?;
    let rollback = read_rollback(row, &target, &sandbox)?;
    let reserved = rollback
        .as_ref()
        .map(|leg| leg.target_finality.closed_launch.as_ref());
    if !source_unlaunched(ctx.lease.phase, reserved, stored) {
        return Ok(None);
    }
    Ok(Some((sandbox, target, rollback)))
}
