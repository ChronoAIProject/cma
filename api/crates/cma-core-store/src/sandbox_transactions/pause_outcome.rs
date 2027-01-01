//! Publish the end of a Pause: the paused Sandbox, or the active one after a cancelled Pause.
//!
//! The Agent log, the waiting commands, the events and the usage belong to
//! other owners. They are passed as functions and run in the same transaction.

use super::operation_completion::{SandboxTerminalWrite, StagedEnd, TerminalCommit};
use super::operation_completion_rules::terminal_replay;
use super::operation_phase::{SandboxPhaseStore, SandboxPhases};
use super::operation_phase_rules::fence_refusal;
use super::pause_outcome_rules::{agent_returns, pause_ends, pause_is_cancelled, wakes_commands};
use super::pause_publication::{can_publish_pause, PauseAgentObservation};
use super::phase_write::{observe_write, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::retained_agents::rules::publishes_after_scope;
use super::retained_agents::{AgentChange, RetainedAgentCalls};
use super::revive_publication::rules::revived_agent_is_own;
use super::{conflict, corrupt, ApplyError};
use crate::agent_log_segments::read_format;
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::conversation_terminal_text::rules::next_sequence;
use crate::guarded::check_fence;
use crate::notice_publication::NoticePublication;
use crate::retained_provider_readback::revive_readback::RetainedReviveRecords;
use crate::retained_revive_agents::{retained_agents, RetainedAgentPublication};
use crate::segment_response::ReadObservation;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, Sandbox, SandboxEvent, SandboxEventKind,
};
use layer2_core::SandboxId;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;

const RECEIPT: &str = "op_pause_receipt_sha256";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// The steps of the other owners. `L` is an audited Agent log.
pub struct PauseOutcomeCalls<S, L> {
    pub agents: RetainedAgentCalls<S, L>,
    /// Release the commands that waited for this Pause, and count them.
    pub release_commands:
        for<'a> fn(&'a S, &'a mut ClientSession, &'a SandboxId, &'a ActiveOpLease) -> Step<'a, u64>,
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, SandboxEvent>,
    /// Append an event and meter it from the revision that this transaction replaces.
    pub append_metered: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
        u64,
    ) -> Step<'a, SandboxEvent>,
    /// Stage the notice of the paused Sandbox after its event.
    pub stage_notice:
        for<'a> fn(&'a S, &'a mut ClientSession, NoticePublication<'a>) -> Step<'a, ()>,
    /// Wake the waiting Agents after a cancelled Pause, and the command worker when it has work.
    pub wake: fn(&S, bool),
}

/// A Pause that ends with its rollback.
pub struct CancelledPause<'a> {
    pub ctx: &'a OperationContext,
    pub proof: QuiescenceProof,
    pub cause: RollbackCause,
    pub at: &'a str,
}

/// The row that a Pause still holds, and the row that proves its earlier end.
#[doc(hidden)]
pub struct PauseRows {
    pub held: Document,
    pub replay: Document,
}

/// One Agent of a cancelled Pause with its row and its change.
struct ReturnedAgent {
    row: Document,
    agent: Agent,
    change: SandboxLifecycleAgentMutation,
    after_scope: bool,
}

/// The staged write of a cancelled Pause and the commands that it released.
struct StagedCancellation {
    write: SandboxTerminalWrite,
    released: u64,
}

impl ReturnedAgent {
    // formal: no decision — Borrow the Agent, its change and its time.
    fn change<'a>(&'a self, at: &'a str) -> AgentChange<'a> {
        AgentChange {
            current: &self.agent,
            change: &self.change,
            at,
        }
    }
}

/// The rows of a cancelled Pause.
#[doc(hidden)]
// formal: blocked — Name the pausing row with its cause, and the active row with its cause and its proof. | BSON | No choice here. | pause_outcome::the_rows_of_a_pause_name_its_receipt
pub fn cancelled_rows(cancelled: &CancelledPause<'_>) -> Result<PauseRows, SandboxStoreError> {
    let encode = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    let proof = bson::serialize_to_bson(cancelled.proof.observation()).map_err(encode)?;
    let cause = bson::serialize_to_bson(&cancelled.cause).map_err(encode)?;
    let (ctx, phase) = (cancelled.ctx, OpExecPhase::FencingRollback);
    let mut held = operation_phase_filter(SandboxStatus::Pausing.as_str(), ctx, phase, true)?;
    held.insert("op_rollback_cause", cause.clone());
    let mut replay = operation_phase_filter(SandboxStatus::Active.as_str(), ctx, phase, false)?;
    replay.insert("op_rollback_cause", cause);
    replay.insert("op_rollback_proof", proof);
    Ok(PauseRows { held, replay })
}

/// The rows of a finished Pause.
#[doc(hidden)]
// formal: blocked — Name the pausing row, and the paused row with the receipt of this proof. | BSON | No choice here. | pause_outcome::the_rows_of_a_pause_name_its_receipt
pub fn paused_rows(ctx: &OperationContext, receipt: &str) -> Result<PauseRows, SandboxStoreError> {
    let phase = OpExecPhase::Executing;
    let mut replay = operation_phase_filter(SandboxStatus::Paused.as_str(), ctx, phase, false)?;
    replay.insert(RECEIPT, receipt);
    let held = operation_phase_filter(SandboxStatus::Pausing.as_str(), ctx, phase, true)?;
    Ok(PauseRows { held, replay })
}

/// The Agents that this Pause parked.
#[doc(hidden)]
// formal: no decision — Name the Sandbox and the lease of this Pause.
pub fn parked_agents(ctx: &OperationContext) -> Document {
    doc! {
        "sandbox_id": ctx.resource_id(),
        "status": "paused",
        "op_lease.op_kind": "pause_sandbox",
        "op_lease.op_id": &ctx.lease.op_id,
    }
}

/// Make one parked Agent ready again.
#[doc(hidden)]
// formal: blocked — Move the Agent to Ready with the next log sequence, then validate it. | Layer 2 aggregates | Decided by sandbox_transactions::pause_outcome_rules::agent_returns and conversation_terminal_text::rules::next_sequence. | pause_outcome::a_cancelled_pause_gives_back_only_its_parked_agents
pub fn returned_agent(
    current: &Agent,
    generation: u64,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, ApplyError> {
    let conversation = &current.conversation;
    if !agent_returns(
        current.status,
        conversation.runtime_generation,
        generation,
        conversation.active_turn.as_ref(),
        conversation.turn_timeout.as_ref(),
    ) {
        return Err(conflict());
    }
    let mut agent = current.clone();
    agent
        .transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(corrupt)?;
    agent.conversation.last_seq = next_sequence(agent.conversation.last_seq)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent.validate_conversation().map_err(corrupt)?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs: vec![AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        }],
    })
}

/// The events of a cancelled Pause, the Sandbox first.
#[doc(hidden)]
// formal: no decision — List the change of the Sandbox and of each given back Agent.
pub fn cancellation_events<'a>(
    current: &Sandbox,
    next: &Sandbox,
    agents: impl Iterator<Item = &'a Agent>,
) -> Vec<SandboxEventKind> {
    let sandbox = SandboxEventKind::StatusChanged {
        from: current.status,
        to: next.status,
    };
    std::iter::once(sandbox)
        .chain(agents.map(|agent| SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        }))
        .collect()
}

impl CoreStore {
    /// Make a pausing Sandbox active again after the rollback of its Pause.
    // formal: blocked — Stage the cancellation, then commit it or read its unknown commit back. | MongoDB driver and async function | Decided by sandbox_transactions::pause_outcome_rules::pause_is_cancelled and sandbox_transactions::pause_outcome_rules::wakes_commands. | pause_outcome::a_foreign_operation_ends_no_pause
    pub async fn publish_retained_pause_cancellation<S, L>(
        &self,
        store: &S,
        cancelled: CancelledPause<'_>,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &PauseOutcomeCalls<S, L>,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        L: Send,
    {
        let ctx = cancelled.ctx;
        if !pause_is_cancelled(&ctx.resource, ctx.lease.op_kind, || {
            cancelled.proof.matches(ctx)
        }) {
            return Ok(Confirmed::Superseded);
        }
        let rows = cancelled_rows(&cancelled)?;
        let phases = pausing(store);
        let mut session = self.pause_session().await?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let staged = self
            .stage_cancelled_pause(&phases, scope, rows, cancelled, prepare, calls)
            .await;
        let (staged, released) = match staged {
            Ok(Ok(staged)) => (Ok(Ok(staged.write)), staged.released),
            Ok(Err(answer)) => (Ok(Err(answer)), 0),
            Err(error) => (Err(error), 0),
        };
        match phases.finish_terminal(&mut session, staged).await? {
            TerminalCommit::Answered(answer) => Ok(answer),
            TerminalCommit::Sent(result) => {
                (calls.wake)(store, wakes_commands(released));
                Ok(result)
            }
        }
    }

    /// Make a pausing Sandbox paused after the provider has conclusively observed
    /// that its compute is absent. The receipt and the retained Home are on the
    /// same parent write as the lifecycle event and its metering.
    // formal: blocked — Stage the publication, then commit it or read its unknown commit back. | MongoDB driver and async function | Decided by sandbox_transactions::pause_outcome_rules::pause_ends. | pause_outcome::a_foreign_operation_ends_no_pause
    pub async fn publish_retained_pause<S, L, O: ReadObservation>(
        &self,
        store: &S,
        (ctx, receipt): (&OperationContext, &str),
        observe: impl FnOnce(&str) -> O,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &PauseOutcomeCalls<S, L>,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
    {
        if !pause_ends(&ctx.resource, ctx.lease.op_kind, ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let rows = paused_rows(ctx, receipt)?;
        let phases = pausing(store);
        let mut session = self.pause_session().await?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let staged = self
            .stage_paused_sandbox(
                &phases,
                scope,
                (ctx, receipt, rows),
                observe,
                prepare,
                calls,
            )
            .await;
        match phases.finish_terminal(&mut session, staged).await? {
            TerminalCommit::Answered(answer) | TerminalCommit::Sent(answer) => Ok(answer),
        }
    }

    // formal: blocked — Open a session. | MongoDB driver | No choice here. A session that does not open is unavailable. | pause_outcome::an_unanswered_read_ends_no_pause
    async fn pause_session(&self) -> Result<ClientSession, SandboxStoreError> {
        let client = self.database().client();
        client.start_session().await.map_err(unavailable)
    }

    /// The row that this Pause holds. Without it, the answer that the caller gives.
    // formal: blocked — Check the fence, read the held row and only then the row of an earlier end. | MongoDB driver | Decided by sandbox_transactions::operation_phase_rules::fence_refusal and sandbox_transactions::operation_completion_rules::terminal_replay. | pause_outcome::an_unanswered_read_ends_no_pause
    async fn held_pause(
        &self,
        scope: &mut TransactionScope<'_>,
        ctx: &OperationContext,
        rows: PauseRows,
    ) -> Result<StagedEnd<Document>, ApplyError> {
        let (sandboxes, id) = (self.sandboxes(), ctx.resource_id());
        let fence = check_fence(&sandboxes, scope.session(), id, ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(Err(refused));
        }
        let held = scope
            .find_one(&sandboxes, rows.held)
            .await
            .map_err(ApplyError::Driver)?;
        if let Some(row) = held {
            return Ok(Ok(row));
        }
        let replay = scope
            .find_projected(&sandboxes, rows.replay, doc! {"_id": 1})
            .await
            .map_err(ApplyError::Driver)?;
        Ok(Err(terminal_replay(replay)))
    }

    /// Write the parent first. Only its applied write lets the Agents, the
    /// commands, the usage and the events follow, in this order.
    // formal: blocked — Read the held row and its parked Agents, then write the parent and every companion in order. | MongoDB driver and async function | Decided by sandbox_transactions::phase_write_rules::phase_next and sandbox_transactions::retained_agents::rules::publishes_after_scope. | pause_outcome::an_unanswered_read_ends_no_pause
    async fn stage_cancelled_pause<S, L>(
        &self,
        phases: &SandboxPhases<'_, S>,
        mut scope: TransactionScope<'_>,
        rows: PauseRows,
        cancelled: CancelledPause<'_>,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &PauseOutcomeCalls<S, L>,
    ) -> Result<StagedEnd<StagedCancellation>, ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        L: Send,
    {
        let CancelledPause {
            ctx,
            proof,
            cause,
            at,
        } = cancelled;
        let store = phases.store;
        let row = match self.held_pause(&mut scope, ctx, rows).await? {
            Ok(row) => row,
            Err(answer) => return Ok(Err(answer)),
        };
        let current = store.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        let next = prepare(&current).map_err(ApplyError::Domain)?;
        let parked = retained_agents(&mut scope, &self.agents(), parked_agents(ctx)).await?;
        let agents = parked
            .into_iter()
            .map(|row| given_back(store, row, &current, ctx.runtime_generation, at))
            .collect::<Result<Vec<_>, _>>()?;
        let events = cancellation_events(&current, &next, agents.iter().map(|one| &one.agent));
        let fields = store
            .replacement_fields(&next)
            .map_err(ApplyError::Domain)?;
        let names = agents.iter().map(|one| one.agent.id.to_string());
        let companion = doc! {
            "parked_agents": names.collect::<Vec<_>>(),
            "events": bson::serialize_to_bson(&events).map_err(corrupt)?,
            "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
        };
        let update = doc! {"$set": fields, "$unset": {"op_retry_at_ms": ""}};
        let write = phases
            .prepare_phase_r(ctx, proof, cause, update, companion)
            .map_err(ApplyError::Domain)?;
        let outcome = phases
            .publish_terminal_in_session(&write, scope.session())
            .await?;
        if phase_next(observe_write(&Ok(outcome))) != PhaseNext::Commit {
            return Ok(Err(outcome));
        }
        let (lease, publication) = (&ctx.lease, RetainedAgentPublication::PauseCancellation);
        for one in agents.iter().filter(|one| !one.after_scope) {
            let change = one.change(at);
            self.publish_retained_agent(
                store,
                &mut scope,
                lease,
                change,
                publication,
                &calls.agents,
            )
            .await?;
        }
        let session = scope.release();
        for one in agents.iter().filter(|one| one.after_scope) {
            let change = one.change(at);
            self.publish_unsegmented_agent(
                store,
                session,
                &one.row,
                change,
                publication,
                &calls.agents,
            )
            .await?;
        }
        let released = (calls.release_commands)(store, session, &next.id, lease).await?;
        store.record_saved(session, &next, current.revision).await?;
        for event in events {
            (calls.append_event)(store, session, &next.id, at.to_owned(), event).await?;
        }
        Ok(Ok(StagedCancellation { write, released }))
    }

    /// Write the paused Sandbox with the receipt of its proof, then its event and its notice.
    // formal: blocked — Read the held row and every Agent, then write the parent, its event and its notice. | MongoDB driver and async function | Decided by sandbox_transactions::pause_publication::can_publish_pause and sandbox_transactions::phase_write_rules::phase_next. | pause_outcome::an_unanswered_read_ends_no_pause
    async fn stage_paused_sandbox<S, L, O: ReadObservation>(
        &self,
        phases: &SandboxPhases<'_, S>,
        mut scope: TransactionScope<'_>,
        (ctx, receipt, rows): (&OperationContext, &str, PauseRows),
        observe: impl FnOnce(&str) -> O,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &PauseOutcomeCalls<S, L>,
    ) -> Result<StagedEnd<SandboxTerminalWrite>, ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
    {
        let store = phases.store;
        let row = match self.held_pause(&mut scope, ctx, rows).await? {
            Ok(row) => row,
            Err(answer) => return Ok(Err(answer)),
        };
        let session = scope.release();
        let current = store.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        let agents = self
            .load_sandbox_agents(&current.id, session, observe, |row| store.decode_agent(row))
            .await?;
        require_paused_agents(&current, &agents)?;
        let next = prepare(&current).map_err(ApplyError::Domain)?;
        let event = SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        };
        let mut fields = store
            .replacement_fields(&next)
            .map_err(ApplyError::Domain)?;
        fields.insert(RECEIPT, receipt);
        let companion = doc! {
            "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
            "event": bson::serialize_to_bson(&event).map_err(corrupt)?,
        };
        let write = phases
            .prepare_phase_c(ctx, doc! {"$set": fields}, companion)
            .map_err(ApplyError::Domain)?;
        let outcome = phases.publish_terminal_in_session(&write, session).await?;
        if phase_next(observe_write(&Ok(outcome))) != PhaseNext::Commit {
            return Ok(Err(outcome));
        }
        let (at, revision) = (next.updated_at.clone(), current.revision);
        (calls.append_metered)(store, session, &next.id, at, event, revision).await?;
        let notice = NoticePublication::SandboxPause {
            before: &current,
            after: &next,
            operation: &ctx.lease.op_id,
            retained_origin: row.get_str("op_pause_cause").ok(),
        };
        (calls.stage_notice)(store, session, notice).await?;
        Ok(Ok(write))
    }
}

// formal: no decision — Name the status of a Sandbox while its Pause runs.
fn pausing<S>(store: &S) -> SandboxPhases<'_, S> {
    SandboxPhases {
        store,
        status: SandboxStatus::Pausing.as_str(),
    }
}

/// Decode one parked Agent and make it ready again.
// formal: core — Refuse an Agent of another Sandbox or owner, then prepare its change. | sandbox_transactions::revive_publication::rules::revived_agent_is_own
fn given_back<S: RetainedReviveRecords>(
    store: &S,
    row: Document,
    sandbox: &Sandbox,
    generation: u64,
    at: &str,
) -> Result<ReturnedAgent, ApplyError> {
    let agent = store.decode_agent(&row).map_err(ApplyError::Domain)?;
    if !revived_agent_is_own(
        (agent.sandbox_id.as_str(), agent.owner.as_str()),
        (sandbox.id.as_str(), sandbox.owner.as_str()),
    ) {
        return Err(conflict());
    }
    let change = returned_agent(&agent, generation, at)?;
    let after_scope = publishes_after_scope(read_format(&row).map_err(ApplyError::Domain)?);
    Ok(ReturnedAgent {
        row,
        agent,
        change,
        after_scope,
    })
}

/// Refuse a paused Sandbox while one of its Agents still works.
#[doc(hidden)]
// formal: core — Name what each Agent still holds. | sandbox_transactions::pause_publication::can_publish_pause
pub fn require_paused_agents(sandbox: &Sandbox, agents: &[Agent]) -> Result<(), ApplyError> {
    let observed = agents
        .iter()
        .map(|agent| PauseAgentObservation {
            sandbox: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
            status: agent.status,
            has_active_turn: agent.conversation.active_turn.is_some(),
            has_turn_timeout: agent.conversation.turn_timeout.is_some(),
        })
        .collect::<Vec<_>>();
    if can_publish_pause(sandbox.id.as_str(), sandbox.owner.as_str(), &observed) {
        Ok(())
    } else {
        Err(conflict())
    }
}
