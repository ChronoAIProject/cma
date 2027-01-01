//! Publish the end of an image update: the paused original, or the reopened Sandbox with its Agents.
//!
//! The Agent log, the credential, the deleted directories, the events and the
//! admission of a Pause belong to other owners. They are passed as functions
//! and run in the same transaction.

use super::image_update_batch_rules::batch_slot;
use super::image_update_permits::{read_rollback, read_target, ImageUpdateReads};
use super::image_update_publication_rules::{
    anchor_is_recorded, answer_is_complete, continued_pause, every_agent_reopens,
    looks_for_continued_pause, suspended_is_original, update_pauses, update_reopens,
};
use super::image_update_reopen::{
    attachment_fields, published_update, reopened_agent, ImageUpdatePublication,
    ImageUpdateReopenChanges, ImageUpdateReopenCompanions, LegacyAgentChange,
};
use super::image_update_reopen_rules::first_update_agent;
use super::image_update_request::rfc3339_from_millis;
use super::image_update_terminal::{
    image_update_replay, require_dispatch, ImageUpdateTerminal, UpdateStatusCalls,
};
use super::image_update_terminal_rules::ended_phase;
use super::operation_completion::{SandboxTerminalWrite, StagedEnd, TerminalCommit};
use super::operation_completion_rules::terminal_replay;
use super::operation_phase::{SandboxPhaseStore, SandboxPhases};
use super::operation_phase_rules::fence_refusal;
use super::phase_write::{observe_write, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::recovery_pause::{recovery_pause_key, recovery_pause_lookup, recovery_pause_successor};
use super::retained_admission_rules::number_after;
use super::retained_agents::rules::publishes_after_scope;
use super::retained_agents::AgentChange;
use super::revive_publication::rules::attachment_matches_status;
use super::revive_publication::RevivePublicationCalls;
use super::{conflict, corrupt, ApplyError};
use crate::agent_log_segments::read_format;
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::guarded::check_fence;
use crate::retained_provider_readback::revive_readback::RetainedReviveRecords;
use crate::retained_revive_agents::try_retained_agents;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use futures_util::future::BoxFuture;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, RuntimeBinding, Sandbox, SandboxHomeRecovery};
use layer2_core::AgentId;
use mongodb::bson::{doc, serialize_to_bson, Document};
use mongodb::ClientSession;
use std::collections::BTreeMap;

/// The status of a Sandbox while its image update runs.
const ROTATING: &str = "rotating";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;
type Verified = Result<ImageUpdateReopenChanges, SandboxStoreError>;

/// The rows that the answer of the receiver is verified against.
pub struct ImageUpdateReopenSnapshot {
    pub sandbox: Sandbox,
    pub agents: Vec<Agent>,
}

/// A rolled back update whose original runtime stays suspended.
pub struct PausedUpdate {
    pub suspended: RuntimeBinding,
    pub proof: QuiescenceProof,
    pub cause: RollbackCause,
}

/// The interrupted Pause that a reopened update resumes.
pub struct ResumedPause<'a> {
    pub ctx: &'a OperationContext,
    pub sandbox: &'a Sandbox,
    pub key: &'a str,
    pub notice: Option<String>,
    pub admitted_at_ms: i64,
}

/// The steps of the other owners. `C` is the credential store and `L` an audited Agent log.
pub struct ImageUpdateReopenCalls<S, C, L> {
    pub companions: RevivePublicationCalls<S, C, L>,
    /// Record the events and the notice of the reopened update.
    pub status: UpdateStatusCalls<S>,
    /// Admit the resumed Pause as the last write of the transaction.
    pub stage_pause: for<'a> fn(&'a S, TransactionScope<'a>, ResumedPause<'a>) -> Step<'a, ()>,
    /// Wake everybody who waited for the update.
    pub wake: fn(&S),
}

/// The operation that ends its update, with the time of the database before its transaction.
#[derive(Clone, Copy)]
struct Attempt<'a> {
    ctx: &'a OperationContext,
    reads: &'a ImageUpdateReads,
    at_ms: i64,
}

/// The rows that the reopened update replaces.
struct HeldUpdate {
    row: Document,
    sandbox: Sandbox,
    rows: Vec<Document>,
    agents: Vec<Agent>,
}

/// The original runtime that a rolled back update leaves suspended.
#[doc(hidden)]
// formal: blocked — Keep the original Home and the notice of an interrupted Pause, clear the recovery and pause the Sandbox. | Layer 2 aggregate | No choice here. suspended_is_original judges the runtime before. | image_update_publication::a_paused_update_keeps_the_original_runtime
pub fn paused_original(
    current: &Sandbox,
    suspended: RuntimeBinding,
    (generation, high_water): (u64, u64),
    at_ms: i64,
) -> Result<Sandbox, ApplyError> {
    current
        .require_unpublished_runtime_quiescence()
        .map_err(|_| conflict())?;
    let mut next = current.clone();
    let interrupted = current
        .retained_home_recovery()
        .and_then(|source| source.resume_pause.as_ref());
    if let Some(pause) = interrupted {
        next.lifecycle.paused_notice.clone_from(&pause.notice);
    }
    next.lifecycle.unpublished_recovery = None;
    next.lifecycle.unpublished_recovery_attempted = false;
    let home = next
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(conflict)?;
    next.runtime = None;
    next.lifecycle.suspended_runtime = Some(Box::new(suspended));
    next.lifecycle.runtime_generation_high_water = high_water;
    next.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: home.identity().map_err(corrupt)?,
        source_generation: generation,
        resume_pause: None,
    }));
    next.transition(SandboxStatus::Paused, rfc3339_from_millis(at_ms)?, None)
        .map_err(corrupt)?;
    next.validate().map_err(corrupt)?;
    Ok(next)
}

/// Refuse a runtime that is not the original of this update.
#[doc(hidden)]
// formal: core — Compare the suspended runtime with the original at the generation of the rollback. | sandbox_transactions::image_update_publication_rules::suspended_is_original
pub fn require_suspended_original(
    suspended: &RuntimeBinding,
    original: &RuntimeBinding,
    (generation, leg): (u64, u64),
) -> Result<(), ApplyError> {
    if suspended_is_original(
        (&suspended.runtime_id, &suspended.runtime_version),
        (&original.runtime_id, &original.runtime_version),
        generation,
        leg,
        || suspended == original,
    ) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// Refuse an Agent that this update did not park.
#[doc(hidden)]
// formal: core — Name the Sandbox, the owner and the status of every held Agent. | sandbox_transactions::image_update_publication_rules::every_agent_reopens
pub fn require_parked_agents(sandbox: &Sandbox, agents: &[Agent]) -> Result<(), ApplyError> {
    let own = (sandbox.id.as_str(), sandbox.owner.as_str());
    let held = agents.iter().map(|agent| {
        let parent = (agent.sandbox_id.as_str(), agent.owner.as_str());
        (parent, agent.status)
    });
    let held: Vec<_> = held.collect();
    if every_agent_reopens(&held, own) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// The companions that the receipt of a reopened update covers.
#[doc(hidden)]
// formal: blocked — Encode the batch, the Agents, their attachments and the deletions in this order. | BSON | No choice here. | image_update_publication::the_receipt_of_a_reopened_update_covers_its_companions
pub fn reopened_companions(
    dispatch_sha256: &str,
    changes: &ImageUpdateReopenChanges,
    attachments: &BTreeMap<AgentId, Document>,
) -> Result<Document, ApplyError> {
    let outcomes = changes
        .agents
        .iter()
        .map(|change| (&change.agent, change.expected_revision, &change.logs))
        .collect::<Vec<_>>();
    let attached = attachments
        .iter()
        .map(|(id, attachment)| doc! {"agent_id": id.as_str(), "runtime_attachment": attachment})
        .collect::<Vec<_>>();
    Ok(doc! {
        "dispatch_sha256": dispatch_sha256,
        "agents": serialize_to_bson(&outcomes).map_err(corrupt)?,
        "attachments": attached,
        "tombstones": serialize_to_bson(&changes.tombstones).map_err(corrupt)?,
    })
}

impl CoreStore {
    /// Pause a Sandbox on its original runtime after the rollback of its update.
    // formal: blocked — Stage the paused original, then commit it or read its unknown commit back. | MongoDB driver and async function | Decided by sandbox_transactions::image_update_publication_rules::update_pauses. | image_update_publication::a_foreign_operation_publishes_no_update
    pub async fn publish_image_update_paused<S: SandboxPhaseStore>(
        &self,
        store: &S,
        ctx: &OperationContext,
        paused: PausedUpdate,
        reads: &ImageUpdateReads,
        status: &UpdateStatusCalls<S>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let lease = &ctx.lease;
        if !update_pauses(lease.op_kind, lease.phase, || paused.proof.matches(ctx)) {
            return Ok(Confirmed::Superseded);
        }
        let phases = rotating(store);
        let at_ms = self.server_time_ms().await?;
        let mut session = self.update_session().await?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let attempt = Attempt { ctx, reads, at_ms };
        let staged = self
            .stage_paused_update(&phases, scope, attempt, paused, status)
            .await;
        match phases.finish_terminal(&mut session, staged).await? {
            TerminalCommit::Answered(answer) | TerminalCommit::Sent(answer) => Ok(answer),
        }
    }

    // formal: blocked — Check the fence, read the rolled back row, then write the paused Sandbox with its events. | MongoDB driver and async function | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::retained_admission_rules::number_after, sandbox_transactions::operation_completion_rules::terminal_replay and sandbox_transactions::phase_write_rules::phase_next. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn stage_paused_update<S: SandboxPhaseStore>(
        &self,
        phases: &SandboxPhases<'_, S>,
        mut scope: TransactionScope<'_>,
        Attempt { ctx, reads, at_ms }: Attempt<'_>,
        paused: PausedUpdate,
        status: &UpdateStatusCalls<S>,
    ) -> Result<StagedEnd<SandboxTerminalWrite>, ApplyError> {
        let (sandboxes, id) = (self.sandboxes(), ctx.resource_id());
        let fence = check_fence(&sandboxes, scope.session(), id, ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(Err(refused));
        }
        let PausedUpdate {
            suspended,
            proof,
            cause,
        } = paused;
        let receipt = content_digest(&(&suspended, proof.observation(), cause)).map_err(corrupt)?;
        let high_water = number_after(ctx.runtime_generation, 1).ok_or_else(conflict)?;
        let held = operation_phase_filter(ROTATING, ctx, OpExecPhase::FencingRollback, true)
            .map_err(ApplyError::Domain)?;
        let row = scope
            .find_one(&sandboxes, held)
            .await
            .map_err(ApplyError::Driver)?;
        let Some(row) = row else {
            let replay =
                image_update_replay(ctx, SandboxStatus::Paused, &receipt, high_water, true)
                    .map_err(ApplyError::Domain)?;
            return self.ended_update(&mut scope, replay).await.map(Err);
        };
        let target = read_target(reads.immutable_image, &row, ctx).map_err(ApplyError::Domain)?;
        let current = (reads.decode_sandbox)(&row).map_err(ApplyError::Domain)?;
        let leg = read_rollback(&row, &target, &current)?.ok_or_else(conflict)?;
        let generation = suspended.provision_generation.ok_or_else(conflict)?;
        let generations = (generation, leg.generation);
        require_suspended_original(&suspended, &target.original, generations)?;
        let mut next = paused_original(&current, suspended, generations, at_ms)?;
        let suspended_generation = signed(generation, "suspended generation").map_err(corrupt)?;
        let end = ImageUpdateTerminal {
            next: &mut next,
            dispatch: None,
            receipt_sha256: &receipt,
            companions: doc! {"suspended_generation": suspended_generation},
            rollback: Some((proof, cause)),
        };
        let (write, _) = phases.prepare_image_update_terminal(reads, ctx, &row, &current, end)?;
        let session = scope.release();
        let outcome = phases.publish_terminal_in_session(&write, session).await?;
        if phase_next(observe_write(&Ok(outcome))) != PhaseNext::Commit {
            return Ok(Err(outcome));
        }
        phases
            .append_image_update_status(session, &current, &next, &ctx.lease.op_id, true, status)
            .await?;
        Ok(Ok(write))
    }

    /// Verify the receipt against the current participants and commit the
    /// parent, every Agent and the exact deletions together.
    // formal: blocked — Stage the reopened update, then commit it or read its unknown commit back. | MongoDB driver and async function | No choice here. The staging and the shared commit step decide. | image_update_publication::an_unanswered_read_publishes_no_update
    pub async fn publish_image_update_reopen<S, C, L>(
        &self,
        store: &S,
        ctx: &OperationContext,
        publication: ImageUpdatePublication<'_, C>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> Verified + Send,
        reads: &ImageUpdateReads,
        calls: &ImageUpdateReopenCalls<S, C, L>,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        L: Send,
    {
        let phases = rotating(store);
        let at_ms = self.server_time_ms().await?;
        let mut session = self.update_session().await?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let attempt = Attempt { ctx, reads, at_ms };
        let staged = self
            .stage_reopened_update(&phases, scope, attempt, publication, verify, calls)
            .await;
        match phases.finish_terminal(&mut session, staged).await? {
            TerminalCommit::Answered(answer) => Ok(answer),
            TerminalCommit::Sent(result) => {
                (calls.wake)(store);
                Ok(result)
            }
        }
    }

    /// Allocate the staged transaction before the publication polls it. Boxing
    /// inside the caller would still reserve its construction temporary there.
    // formal: no decision — Box the staging.
    fn stage_reopened_update<'a, 's: 'a, S, C, L>(
        &'a self,
        phases: &'a SandboxPhases<'a, S>,
        scope: TransactionScope<'s>,
        attempt: Attempt<'a>,
        publication: ImageUpdatePublication<'a, C>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> Verified + Send + 'a,
        calls: &'a ImageUpdateReopenCalls<S, C, L>,
    ) -> Step<'a, StagedEnd<SandboxTerminalWrite>>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        L: Send,
    {
        Box::pin(self.write_reopened_update(phases, scope, attempt, publication, verify, calls))
    }

    /// The row that this update holds. Without it, the answer that the caller gives.
    // formal: blocked — Check the fence, read the held row and only then the row of an earlier end. | MongoDB driver | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::image_update_publication_rules::looks_for_continued_pause and sandbox_transactions::image_update_publication_rules::continued_pause. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn held_update<C>(
        &self,
        scope: &mut TransactionScope<'_>,
        ctx: &OperationContext,
        publication: &ImageUpdatePublication<'_, C>,
    ) -> Result<StagedEnd<Document>, ApplyError> {
        let (sandboxes, id) = (self.sandboxes(), ctx.resource_id());
        let fence = check_fence(&sandboxes, scope.session(), id, ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            if !looks_for_continued_pause(&refused) {
                return Ok(Err(refused));
            }
            let pause = recovery_pause_lookup(ctx, published_update(publication))?;
            let pause = scope
                .find_projected(&sandboxes, pause, doc! {"_id": 1})
                .await
                .map_err(ApplyError::Driver)?;
            return Ok(Err(continued_pause(pause)));
        }
        let held = operation_phase_filter(ROTATING, ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let row = scope
            .find_one(&sandboxes, held)
            .await
            .map_err(ApplyError::Driver)?;
        if let Some(row) = row {
            return Ok(Ok(row));
        }
        let replay = image_update_replay(
            ctx,
            SandboxStatus::Active,
            publication.receipt_sha256,
            publication.dispatch.receiver.generation,
            publication.rollback.is_some(),
        )
        .map_err(ApplyError::Domain)?;
        self.ended_update(scope, replay).await.map(Err)
    }

    // formal: blocked — Read the row that records this end. | MongoDB driver | Decided by sandbox_transactions::operation_completion_rules::terminal_replay. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn ended_update(
        &self,
        scope: &mut TransactionScope<'_>,
        replay: Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        let row = scope
            .find_projected(&self.sandboxes(), replay, doc! {"_id": 1})
            .await
            .map_err(ApplyError::Driver)?;
        Ok(terminal_replay(row))
    }

    /// Record on its own row that the original is reopened, before its deadline.
    // formal: blocked — Write the receipt of the original on the held row. | MongoDB driver | Decided by sandbox_transactions::image_update_publication_rules::anchor_is_recorded. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn record_anchor(
        &self,
        scope: &mut TransactionScope<'_>,
        ctx: &OperationContext,
        deadline: i64,
        receipt: &str,
    ) -> Result<bool, ApplyError> {
        let held = operation_phase_filter(ROTATING, ctx, ctx.lease.phase, true)
            .map_err(ApplyError::Domain)?;
        let filter = doc! {"$and": [held, {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}}]};
        let update = doc! {"$set": {"op_image_update_anchor_receipt": receipt}};
        let written = scope
            .update_one(&self.sandboxes(), filter, update)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(anchor_is_recorded(written.matched_count))
    }

    /// Read the Sandbox and the Agents that the answer of the receiver covers.
    // formal: blocked — Compare the stored batch, then read every paused Agent of the Sandbox. | MongoDB driver | Decided by sandbox_transactions::image_update_publication_rules::agent_reopens. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn held_participants<S: RetainedReviveRecords, C>(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
        row: Document,
        (attempt, publication): (Attempt<'_>, &ImageUpdatePublication<'_, C>),
    ) -> Result<HeldUpdate, ApplyError> {
        let field = batch_slot(ended_phase(publication.rollback.is_some())).field;
        require_dispatch(&row, field, Some(publication.dispatch))?;
        let sandbox = (attempt.reads.decode_sandbox)(&row).map_err(ApplyError::Domain)?;
        let filter = doc! {"sandbox_id": attempt.ctx.resource_id(), "status": "paused"};
        let rows = try_retained_agents(scope, &self.agents(), filter)
            .await?
            .ok_or_else(conflict)?;
        let agents = rows
            .iter()
            .map(|row| store.decode_agent(row))
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        require_parked_agents(&sandbox, &agents)?;
        Ok(HeldUpdate {
            row,
            sandbox,
            rows,
            agents,
        })
    }

    /// Publish the Agents with log segments in the scope and give the others back.
    // formal: blocked — Publish each answered Agent, and keep one without segments for the companions. | MongoDB driver | Decided by sandbox_transactions::image_update_reopen_rules::first_update_agent, sandbox_transactions::revive_publication::rules::attachment_matches_status and sandbox_transactions::retained_agents::rules::publishes_after_scope. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn reopen_agents<'a, S, C, L>(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
        (lease, rolled_back): (&'a ActiveOpLease, bool),
        held: &'a HeldUpdate,
        (changes, attachments): (
            &'a ImageUpdateReopenChanges,
            &'a BTreeMap<AgentId, Document>,
        ),
        calls: &ImageUpdateReopenCalls<S, C, L>,
    ) -> Result<Vec<LegacyAgentChange<'a>>, ApplyError> {
        let mut later = Vec::new();
        let ids: Vec<_> = held
            .rows
            .iter()
            .zip(&held.agents)
            .map(|(_, agent)| agent.id.as_str())
            .collect();
        for change in &changes.agents {
            let index = first_update_agent(&ids, change.agent.id.as_str()).ok_or_else(conflict)?;
            let (row, current) = (&held.rows[index], &held.agents[index]);
            let attachment = attachments.get(&current.id);
            if !attachment_matches_status(attachment.is_some(), change.agent.status) {
                return Err(conflict());
            }
            if publishes_after_scope(read_format(row).map_err(ApplyError::Domain)?) {
                later.push((row, current, change, attachment));
                continue;
            }
            let agent = AgentChange {
                current,
                change,
                at: &changes.next.updated_at,
            };
            let publication = reopened_agent(rolled_back, attachment, &lease.op_id);
            let agents = &calls.companions.agents;
            self.publish_retained_agent(store, scope, lease, agent, publication, agents)
                .await?;
        }
        Ok(later)
    }

    /// Write the parent first. Only its applied write lets the Agents, the
    /// companions and the resumed Pause follow, in this order.
    // formal: blocked — Verify the answer against the held rows, then write the parent and every companion in order. | MongoDB driver and async function | Decided by sandbox_transactions::image_update_publication_rules::update_reopens, sandbox_transactions::image_update_publication_rules::answer_is_complete and sandbox_transactions::phase_write_rules::phase_next. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn write_reopened_update<S, C, L>(
        &self,
        phases: &SandboxPhases<'_, S>,
        mut scope: TransactionScope<'_>,
        attempt: Attempt<'_>,
        publication: ImageUpdatePublication<'_, C>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> Verified + Send,
        calls: &ImageUpdateReopenCalls<S, C, L>,
    ) -> Result<StagedEnd<SandboxTerminalWrite>, ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        L: Send,
    {
        let (ctx, store) = (attempt.ctx, phases.store);
        let rolled_back = publication.rollback.is_some();
        if !update_reopens(ctx.lease.op_kind, ctx.lease.phase, rolled_back) {
            return Ok(Err(Confirmed::Superseded));
        }
        let row = match self.held_update(&mut scope, ctx, &publication).await? {
            Ok(row) => row,
            Err(answer) => return Ok(Err(answer)),
        };
        let held = self
            .held_participants(store, &mut scope, row, (attempt, &publication))
            .await?;
        let mut changes = verify(ImageUpdateReopenSnapshot {
            sandbox: held.sandbox.clone(),
            agents: held.agents.clone(),
        })
        .map_err(ApplyError::Domain)?;
        if !answer_is_complete(changes.agents.len(), held.agents.len(), || {
            changes.tombstones == publication.dispatch.tombstones
        }) {
            return Err(conflict());
        }
        let attachments = attachment_fields(ctx, &held.rows, &held.agents, &changes)?;
        let batch = publication.dispatch;
        let companions = reopened_companions(&batch.payload_sha256, &changes, &attachments)?;
        let interrupted = held
            .sandbox
            .retained_home_recovery()
            .and_then(|source| source.resume_pause.clone());
        let successor = interrupted
            .as_ref()
            .map(|pause| recovery_pause_successor(ctx, published_update(&publication), pause))
            .transpose()?;
        let end = ImageUpdateTerminal {
            next: &mut changes.next,
            dispatch: Some(batch),
            receipt_sha256: publication.receipt_sha256,
            companions,
            rollback: publication.rollback,
        };
        let (mut write, deadline) = phases.prepare_image_update_terminal(
            attempt.reads,
            ctx,
            &held.row,
            &held.sandbox,
            end,
        )?;
        if let Some(deadline) = deadline {
            let receipt = publication.receipt_sha256;
            if !self
                .record_anchor(&mut scope, ctx, deadline, receipt)
                .await?
            {
                return Ok(Err(Confirmed::Superseded));
            }
        }
        let outcome = phases
            .publish_terminal_in_session(&write, scope.session())
            .await?;
        if phase_next(observe_write(&Ok(outcome))) != PhaseNext::Commit {
            return Ok(Err(outcome));
        }
        let leg = (&ctx.lease, rolled_back);
        let legacy = self
            .reopen_agents(
                store,
                &mut scope,
                leg,
                &held,
                (&changes, &attachments),
                calls,
            )
            .await?;
        let companions = ImageUpdateReopenCompanions {
            ctx,
            before: &held.sandbox,
            after: &changes.next,
            authority: publication.credential,
            custody: publication.custody,
            rollback: rolled_back,
            legacy,
            tombstones: &changes.tombstones,
        };
        Box::pin(self.record_update_reopen(
            store,
            scope.session(),
            companions,
            (&calls.companions, &calls.status),
        ))
        .await?;
        if let Some((pause, successor)) = interrupted.zip(successor) {
            let key = recovery_pause_key(ctx);
            let resumed = ResumedPause {
                ctx,
                sandbox: &changes.next,
                key: &key,
                notice: pause.notice,
                admitted_at_ms: attempt.at_ms,
            };
            (calls.stage_pause)(store, scope, resumed).await?;
            write.hand_to_pause(successor)?;
        }
        Ok(Ok(write))
    }

    // formal: blocked — Open a session. | MongoDB driver | No choice here. A session that does not open is unavailable. | image_update_publication::an_unanswered_read_publishes_no_update
    async fn update_session(&self) -> Result<ClientSession, SandboxStoreError> {
        let client = self.database().client();
        client.start_session().await.map_err(unavailable)
    }
}

// formal: no decision — Name the status of a Sandbox while its update runs.
fn rotating<S>(store: &S) -> SandboxPhases<'_, S> {
    SandboxPhases {
        store,
        status: ROTATING,
    }
}
