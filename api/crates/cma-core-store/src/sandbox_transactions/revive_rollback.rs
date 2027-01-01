//! Publish the rollback of a Revive with its commands, its credential and its usage.
//!
//! The commands, the credential record and the debt of a revocation belong to
//! other owners. They are passed as functions and run in the same session.

use super::operation_completion::SandboxTerminalWrite;
use super::operation_completion_rules::terminal_replay;
use super::operation_phase::{value, SandboxPhaseStore, SandboxPhases};
use super::operation_phase_rules::fence_refusal;
use super::phase_write::{observe_write, store_error, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::revive_command_settlement::{PublishedRevive, REVIVE_TRIGGER_COMMAND};
use super::{conflict, corrupt, ApplyError};
use crate::guarded::check_fence;
use crate::retained_provider_readback::revive_readback::RetainedReviveRecords;
use crate::retained_provider_readback::settlement_rules::{
    settled_commit, staged_terminal, SettledCommit, StagedTerminal,
};
use crate::retained_provider_readback::ReviveCredentialRenewal;
use crate::transaction_terminal::publication::{commit_transaction, start_transaction};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use cma_sandbox_domain::home_restore_custody::revive_restore_pin;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::CommandFailure;
use layer2_core::sandbox::lifecycle::{OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxEvent, SandboxEventKind};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::Serialize;

#[doc(hidden)]
pub mod rules;
use rules::{revive_rolls_back, spent_generation};

const ROLLBACK_RECEIPT: &str = "op_revive_rollback_sha256";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// What the worker found out before it publishes the rollback.
pub struct ReviveRollback<'a> {
    pub proof: QuiescenceProof,
    pub cause: RollbackCause,
    pub failure: CommandFailure,
    /// The digest of the evidence, which a replay must repeat.
    pub proof_sha256: &'a str,
}

/// The steps of other owners. `C` keeps the credentials and `T` names one that
/// must be revoked.
pub struct ReviveRollbackCalls<S, C, T> {
    pub encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    /// The credential that this Revive issued or may have issued.
    pub issued: for<'a> fn(
        &'a C,
        &'a mut ClientSession,
        &'a Sandbox,
        &'a OperationContext,
        u64,
    ) -> Step<'a, Option<T>>,
    /// Owe the revocation of that credential from this server time on.
    pub revoke: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a OperationContext,
        &'a Sandbox,
        T,
        i64,
    ) -> Step<'a, ()>,
    /// Fail the command that started this Revive, if the parent row names one.
    pub fail_trigger: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        PublishedRevive<'a>,
        &'a Document,
        &'a CommandFailure,
    ) -> Step<'a, ()>,
    /// Fail the commands that one paused Agent waits for.
    pub fail_agent: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        PublishedRevive<'a>,
        &'a AgentId,
        &'a CommandFailure,
    ) -> Step<'a, ()>,
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, SandboxEvent>,
    /// Wake the workers after a confirmed publication.
    pub wake: fn(&S),
}

/// The rows of this rollback before and after its publication.
#[doc(hidden)]
pub struct RollbackRows {
    pub current: Document,
    pub replay: Document,
}

/// The rolled back Sandbox and what its rollback leaves to settle.
struct PreparedRollback<T> {
    previous: Sandbox,
    next: Sandbox,
    agents: Vec<Agent>,
    issued: Option<T>,
}

impl CoreStore {
    /// Return a reviving Sandbox to Paused and fail the commands behind it.
    // formal: blocked — Stage the rollback, then commit it or read its unknown commit back. | MongoDB driver and async function | Decided by sandbox_transactions::revive_rollback::rules::revive_rolls_back, retained_provider_readback::settlement_rules::staged_terminal and retained_provider_readback::settlement_rules::settled_commit. | revive_rollback::a_foreign_operation_reads_nothing
    pub async fn publish_rolled_back_revive<S, C, T>(
        &self,
        (store, credentials): (&S, &C),
        ctx: &OperationContext,
        rollback: ReviveRollback<'_>,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &ReviveRollbackCalls<S, C, T>,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        T: Serialize + Send,
    {
        if !revive_rolls_back(&ctx.resource, ctx.lease.op_kind, ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let rows = rollback_rows(ctx, &rollback)?;
        let phases = SandboxPhases {
            store,
            status: SandboxStatus::Reviving.as_str(),
        };
        let mut session = self
            .database()
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let (cause, proof_sha256) = (rollback.cause, rollback.proof_sha256);
        let staged = self
            .stage_rolled_back_revive(
                (&phases, credentials),
                &mut session,
                ctx,
                (rows, rollback),
                prepare,
                calls,
            )
            .await;
        let (staged, terminal) = match staged {
            Ok((outcome, write)) => (Ok(outcome), write),
            Err(error) => (Err(error), None),
        };
        let write = match staged_terminal(staged, terminal) {
            StagedTerminal::Commit(write) => write,
            StagedTerminal::Abort(outcome) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return outcome.map_err(store_error);
            }
        };
        let result = match settled_commit(commit_transaction(&mut session).await) {
            SettledCommit::Applied => Confirmed::Applied(()),
            SettledCommit::ReadBack(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await?
            }
            SettledCommit::Unavailable(error) => return Err(unavailable(error)),
        };
        (calls.wake)(store);
        tracing::info!(
            sandbox_id = %ctx.sandbox_id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            cause = ?cause,
            receipt_sha256 = %proof_sha256,
            "Revive rollback publication confirmed"
        );
        Ok(result)
    }

    /// Write the parent first. Only its applied write lets the companions follow.
    // formal: blocked — Check the fence, read the reviving row, then write the parent and every companion in order. | MongoDB driver and async function | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::operation_completion_rules::terminal_replay and cma_sandbox_domain::home_restore_custody::revive_restore_pin. | revive_rollback::an_unanswered_fence_stages_nothing
    async fn stage_rolled_back_revive<S, C, T>(
        &self,
        (phases, credentials): (&SandboxPhases<'_, S>, &C),
        session: &mut ClientSession,
        ctx: &OperationContext,
        (rows, rollback): (RollbackRows, ReviveRollback<'_>),
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &ReviveRollbackCalls<S, C, T>,
    ) -> Result<(Confirmed<()>, Option<SandboxTerminalWrite>), ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        T: Serialize + Send,
    {
        let store = phases.store;
        let fence = check_fence(
            &self.sandboxes(),
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok((refused, None));
        }
        let row = self
            .sandboxes()
            .find_one(rows.current)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let Some(row) = row else {
            let replay = self
                .sandboxes()
                .find_one(rows.replay)
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            return Ok((terminal_replay(replay), None));
        };
        let previous = store.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        if revive_restore_pin(
            previous
                .lifecycle
                .home_restore
                .as_deref()
                .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
            &ctx.lease.op_id,
        ) {
            return Ok((Confirmed::Superseded, None));
        }
        let prepared = self
            .prepare_rolled_back_revive(
                (store, credentials),
                session,
                ctx,
                (&row, previous),
                prepare,
                calls,
            )
            .await?;
        let event = SandboxEventKind::StatusChanged {
            from: prepared.previous.status,
            to: prepared.next.status,
        };
        let (mutation, companion) = rollback_write(
            (&prepared.previous, &prepared.next),
            &prepared.agents,
            (&rollback, &event),
            prepared.issued.as_ref(),
            calls.encode,
        )
        .map_err(ApplyError::Domain)?;
        let write = phases
            .prepare_phase_r(ctx, rollback.proof, rollback.cause, mutation, companion)
            .map_err(ApplyError::Domain)?;
        let outcome = phases.publish_terminal_in_session(&write, session).await?;
        if phase_next(observe_write(&Ok(outcome))) != PhaseNext::Commit {
            return Ok((outcome, None));
        }
        let PreparedRollback {
            previous,
            next,
            agents,
            issued,
        } = prepared;
        if let Some(target) = issued {
            let now_ms = self.server_time_ms().await.map_err(ApplyError::Domain)?;
            (calls.revoke)(store, session, ctx, &previous, target, now_ms).await?;
        }
        let revive = PublishedRevive {
            sandbox_id: &previous.id,
            op_id: &ctx.lease.op_id,
            op_fence: ctx.lease.op_fence,
        };
        let failure = &rollback.failure;
        (calls.fail_trigger)(store, session, revive, &row, failure).await?;
        for agent in &agents {
            (calls.fail_agent)(store, session, revive, &agent.id, failure).await?;
        }
        store
            .record_saved(session, &next, previous.revision)
            .await?;
        (calls.append_event)(store, session, &next.id, failure.at.clone(), event).await?;
        Ok((Confirmed::Applied(()), Some(write)))
    }

    /// The paused Sandbox, its Agents and the credential to revoke.
    // formal: blocked — Prepare the Sandbox, ask for its credential, then require that every Agent is parked. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::revive_rollback::rules::spent_generation. A working Agent is a conflict. | revive_rollback::an_unanswered_fence_stages_nothing
    async fn prepare_rolled_back_revive<S, C, T>(
        &self,
        (store, credentials): (&S, &C),
        session: &mut ClientSession,
        ctx: &OperationContext,
        (row, previous): (&Document, Sandbox),
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
        calls: &ReviveRollbackCalls<S, C, T>,
    ) -> Result<PreparedRollback<T>, ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        T: Send,
    {
        let mut next = prepare(&previous).map_err(ApplyError::Domain)?;
        let renewed =
            ReviveCredentialRenewal::admitted(row, &previous).map_err(ApplyError::Domain)?;
        let mut issued = None;
        if let Some(generation) = renewed {
            issued = (calls.issued)(credentials, session, &previous, ctx, generation).await?;
            if let Some(spent) = spent_generation(issued.as_ref(), generation) {
                next.credential.key_generation = spent;
                next.validate().map_err(corrupt)?;
            }
        }
        let working = self
            .agents()
            .find_one(working_agent_filter(previous.id.as_str()))
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if working.is_some() {
            return Err(conflict());
        }
        let agents = self
            .read_paused_revive_agents(store, &previous, session)
            .await?;
        Ok(PreparedRollback {
            previous,
            next,
            agents,
            issued,
        })
    }
}

/// The reviving row that may be rolled back, and the paused row that proves an
/// earlier publication of the same rollback.
// formal: blocked — Name the held row and the receipt with the cause. | BSON | No choice here. Both name the recorded cause. | revive_rollback::a_replay_repeats_the_cause_and_the_evidence
pub fn rollback_rows(
    ctx: &OperationContext,
    rollback: &ReviveRollback<'_>,
) -> Result<RollbackRows, SandboxStoreError> {
    let phase = OpExecPhase::FencingRollback;
    let cause = value(&rollback.cause)?;
    let mut current = operation_phase_filter(SandboxStatus::Reviving.as_str(), ctx, phase, true)?;
    current.insert("op_rollback_cause", cause.clone());
    let mut replay = operation_phase_filter(SandboxStatus::Paused.as_str(), ctx, phase, false)?;
    replay.insert("op_rollback_cause", cause);
    replay.insert(ROLLBACK_RECEIPT, rollback.proof_sha256);
    Ok(RollbackRows { current, replay })
}

/// An Agent that runs, or that starts with an open turn.
// formal: blocked — Name the Agents of one Sandbox that may still work. | BSON | No choice here. The filter holds the comparison. | revive_rollback::an_agent_with_an_open_turn_still_works
pub fn working_agent_filter(sandbox_id: &str) -> Document {
    doc! {
        "sandbox_id": sandbox_id,
        "$or": [
            {"status": {"$in": ["ready", "working", "waiting_approval"]}},
            {"status": "starting", "record.conversation.active_turn": {"$ne": Bson::Null}},
            {"status": "starting", "record.conversation.turn_timeout": {"$ne": Bson::Null}},
        ],
    }
}

/// The write of the parent and the result that its receipt covers.
// formal: blocked — Encode the paused Sandbox and clear the fields of the Revive. | BSON and Layer 2 Sandbox aggregate | No choice here. A value without a stored form is corrupt. | revive_rollback::a_rollback_stores_its_receipt_and_clears_the_revive
pub fn rollback_write<T: Serialize>(
    (previous, next): (&Sandbox, &Sandbox),
    agents: &[Agent],
    (rollback, event): (&ReviveRollback<'_>, &SandboxEventKind),
    issued: Option<&T>,
    encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
) -> Result<(Document, Document), SandboxStoreError> {
    let mut fields = encode(next)?;
    fields.insert(ROLLBACK_RECEIPT, rollback.proof_sha256);
    fields.remove("pending_followup_update");
    let paused_agents = agents
        .iter()
        .map(|agent| agent.id.as_str())
        .collect::<Vec<_>>();
    let mutation = doc! {"$set": fields, "$unset": {
        "pending_followup_update": "",
        "op_retry_at_ms": "",
        "op_revive_credential_renewal": "",
        REVIVE_TRIGGER_COMMAND: "",
    }};
    let companion = doc! {
        "wake_failure": value(&rollback.failure)?,
        "paused_agents": paused_agents,
        "event": value(event)?,
        "credential_target": value(&issued)?,
        "previous_revision": signed(previous.revision, "Sandbox revision")
            .map_err(SandboxStoreError::Corrupt)?,
    };
    Ok((mutation, companion))
}
