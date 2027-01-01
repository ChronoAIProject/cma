//! Publish and confirm the terminal write that ends one Sandbox operation.

use super::operation_completion_rules::{
    rollback_admission, status_copy, terminal_answer, terminal_plan, terminal_replay,
    terminal_status, terminal_update, RollbackRefusal, StatusCopy, TerminalAnswer, TerminalGuard,
    TerminalOperator, TerminalUpdateRefusal,
};
use super::operation_phase::{value, SandboxPhaseStore, SandboxPhases, CAUSE};
use super::phase_write::{observe_commit, store_error, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::recovery_pause::RecoveryPauseSuccessor;
use super::recovery_pause_rules::{pause_follows_update, UpdateWrite};
use super::{conflict, ApplyError};
use crate::create_rollback::terminal_receipt;
use crate::guarded::transition_with_fence_where;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;
use sha2::{Digest, Sha256};

const TERMINAL_RESULT: &str = "op_terminal_result";
const COMMITTED_PHASE: &str = "op_committed_phase";
const ROLLBACK_PROOF: &str = "op_rollback_proof";

/// One prepared terminal write with its exact receipt. Only the operations of
/// this module build or change it.
pub struct SandboxTerminalWrite {
    resource_id: String,
    status: &'static str,
    fence: u64,
    predicate: Document,
    replay: Document,
    mutation: Document,
}

impl SandboxTerminalWrite {
    /// The exact operation, fence and receipt digest this write settles,
    /// for a caller that classifies a settled terminal with reads alone.
    // formal: no decision — Borrow the receipt.
    pub fn replay(&self) -> &Document {
        &self.replay
    }

    /// The update as it is sent, with its receipt.
    // formal: no decision — Borrow the update.
    pub fn mutation(&self) -> &Document {
        &self.mutation
    }

    /// Settle an image update by the Pause that follows it in the same
    /// transaction. The Pause has replaced the lease that the receipt named.
    /// A Pause of another update is refused and leaves the receipt as it is.
    // formal: core — Accept only the Pause that names exactly the results of this update. | BSON | The stored result is read from the prepared mutation. | sandbox_transactions::recovery_pause_rules::pause_follows_update
    pub fn hand_to_pause(&mut self, pause: RecoveryPauseSuccessor) -> Result<(), ApplyError> {
        let prepared = UpdateWrite {
            resource_id: &self.resource_id,
            fence: self.fence,
        };
        let result = self
            .mutation
            .get_document("$set")
            .and_then(|fields| fields.get_document("op_image_update_result"))
            .ok();
        if !pause_follows_update(&prepared, &pause.update(), pause.rolled_back(), |name| {
            let named = pause.results().get(name);
            named.is_some() && result.and_then(|result| result.get(name)) == named
        }) {
            return Err(conflict());
        }
        self.replay = pause.into_predicate();
        Ok(())
    }
}

/// What an attempt staged, or the answer that is known without a commit.
pub type StagedEnd<T> = Result<T, Confirmed<()>>;

/// The end of one attempt.
pub enum TerminalCommit {
    /// No commit was sent.
    Answered(Confirmed<()>),
    /// The write was committed, or its unknown commit was read back.
    Sent(Confirmed<()>),
}

impl<S: SandboxPhaseStore> SandboxPhases<'_, S> {
    // formal: blocked — Prepare the commit of an executing attempt. | BSON | No choice here. The shared preparation decides. | sandbox_operation_completion::a_commit_records_its_status_phase_and_receipt
    pub fn prepare_phase_c(
        &self,
        ctx: &OperationContext,
        mutation: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        self.prepare_terminal(ctx, None, mutation, companion_result)
    }

    // formal: core — Judge the proof and a cancelled Pause, then prepare the rollback. | sandbox_transactions::operation_completion_rules::rollback_admission
    pub fn prepare_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        mutation: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        let status = mutation
            .get_document("$set")
            .and_then(|fields| fields.get_str("status"))
            .ok();
        rollback_admission(
            || proof.matches(ctx),
            ctx.lease.op_kind,
            status,
            proof.observation(),
        )
        .map_err(|refusal| {
            SandboxStoreError::InvalidTransaction(match refusal {
                RollbackRefusal::ForeignProof => "rollback proof does not match current authority",
                RollbackRefusal::RuntimeNotRetained => {
                    "Pause cancellation requires the original live runtime"
                }
            })
        })?;
        self.prepare_terminal(ctx, Some((cause, proof)), mutation, companion_result)
    }

    /// Prepare the rollback of a prepared Create.
    ///
    /// The receipt digest covers the canonical set-only publication, so an
    /// identical replay of a terminal settled before retry cleanup still
    /// matches it. Settled work then drops the transient retry schedule. The
    /// durable lease, terminal digest, cause and proof remain.
    // formal: blocked — Drop the retry schedule after the digest and require the terminal status in the receipt. | BSON | No choice here. The two calls decide. | sandbox_operation_completion::a_create_rollback_drops_its_retry_outside_the_digest
    pub fn prepare_create_rollback(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        fields: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        let mut write =
            self.prepare_phase_r(ctx, proof, cause, doc! {"$set": fields}, companion_result)?;
        write
            .mutation
            .insert("$unset", doc! { "op_retry_at_ms": "", "op_attempt": "" });
        write.replay = terminal_receipt::predicate(write.replay);
        Ok(write)
    }

    // formal: blocked — Bind the planned phase, the next status and the guard into one write with its digest. | BSON and SHA-256 | Decided by sandbox_transactions::operation_completion_rules::terminal_plan, sandbox_transactions::operation_completion_rules::terminal_status and sandbox_transactions::operation_completion_rules::status_copy. | sandbox_operation_completion::a_commit_records_its_status_phase_and_receipt
    fn prepare_terminal(
        &self,
        ctx: &OperationContext,
        rollback: Option<(RollbackCause, QuiescenceProof)>,
        mut mutation: Document,
        companion_result: Document,
    ) -> Result<SandboxTerminalWrite, SandboxStoreError> {
        let plan = terminal_plan(ctx.lease.phase, rollback).ok_or(
            SandboxStoreError::InvalidTransaction("terminal phase disagrees with custody"),
        )?;
        validate_terminal_update(&mutation)?;
        let fields = mutation.get_document_mut("$set").map_err(|_| {
            SandboxStoreError::InvalidTransaction("phase publication has no fields")
        })?;
        let status = terminal_status(fields.get_str("status").ok(), self.status)
            .ok_or(SandboxStoreError::InvalidTransaction(
                "phase publication must leave the operation's in-flight status",
            ))?
            .to_owned();
        match status_copy(fields.get_document_mut("record").ok()) {
            StatusCopy::Inside(record) => record.insert("status", status),
            StatusCopy::Path => fields.insert("record.status", status),
        };
        fields.insert(COMMITTED_PHASE, value(&plan.phase)?);

        let authority = self.filters(ctx, plan.phase, true)?;
        let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
        let deadline_or_cause = match plan.guard {
            TerminalGuard::Recorded((cause, proof)) => {
                fields.insert(ROLLBACK_PROOF, value(proof.observation())?);
                doc! { CAUSE: value(&cause)? }
            }
            TerminalGuard::BeforeDeadline => {
                doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }
            }
        };
        let predicate = doc! {
            "$and": [authority.clone(), deadline_or_cause.clone()],
            "op_terminal_result.op_fence": { "$ne": fence },
        };
        // Include the producer's stable companion result as well as the parent
        // update. Both become durable in the caller's transaction.
        let encoded = bson::serialize_to_vec(&doc! {
            "source": authority,
            "condition": deadline_or_cause,
            "mutation": &mutation,
            "companions": companion_result,
        })
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let receipt = doc! {
            "op_fence": fence,
            "sha256": format!("{:x}", Sha256::digest(encoded)),
        };
        mutation
            .get_document_mut("$set")
            .expect("validated terminal update")
            .insert(TERMINAL_RESULT, receipt.clone());
        let replay = doc! {
            "_id": ctx.resource_id(),
            "op_lease.op_fence": fence,
            "op_lease.op_id": &ctx.lease.op_id,
            "op_lease.op_kind": value(&ctx.lease.op_kind)?,
            // Plain equality would also match a list that holds the receipt.
            TERMINAL_RESULT: { "$eq": receipt, "$not": { "$type": "array" } },
        };
        Ok(SandboxTerminalWrite {
            resource_id: ctx.resource_id().to_owned(),
            status: self.status,
            fence: ctx.lease.op_fence,
            predicate,
            replay,
            mutation,
        })
    }

    /// Stage the parent update before companion writes. The caller commits or
    /// aborts the same transaction. Only Applied authorizes new companion writes.
    // formal: blocked — Send the guarded write, and read its receipt when it was superseded. | MongoDB driver | Decided by sandbox_transactions::operation_completion_rules::terminal_answer and sandbox_transactions::operation_completion_rules::terminal_replay. | sandbox_operation_completion::an_unanswered_terminal_write_publishes_nothing
    pub async fn publish_terminal_in_session(
        &self,
        write: &SandboxTerminalWrite,
        session: &mut ClientSession,
    ) -> Result<Confirmed<()>, ApplyError> {
        let sandboxes = self.store.core().sandboxes();
        // The guarded update checks the fence and classifies a miss before replay.
        // A separate snapshot read here would race the owner's lease renewal.
        let outcome = transition_with_fence_where(
            &sandboxes,
            session,
            &write.resource_id,
            write.fence,
            write.status,
            write.predicate.clone(),
            write.mutation.clone(),
        )
        .await;
        self.store.record_transition(&outcome);
        match terminal_answer(outcome?) {
            TerminalAnswer::Settled(result) => Ok(result),
            TerminalAnswer::ReadReceipt => {
                let receipt = sandboxes
                    .find_one(write.replay.clone())
                    .session(session)
                    .await
                    .map_err(ApplyError::Driver)?;
                Ok(terminal_replay(receipt))
            }
        }
    }

    /// Resolve an ambiguous commit against the same receipt used for replay.
    // formal: blocked — Read the receipt of an unknown commit. | MongoDB driver | No choice here. The readback confirms the exact receipt or keeps the error. | sandbox_operation_completion::an_unread_receipt_confirms_no_commit
    pub async fn confirm_terminal_commit(
        &self,
        session: &ClientSession,
        write: &SandboxTerminalWrite,
        error: mongodb::error::Error,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.store
            .read_operation_commit(session, write.replay.clone(), error)
            .await?;
        Ok(Confirmed::Replayed(()))
    }

    /// Commit a staged write. Without one, abort and give the known answer.
    // formal: blocked — Commit the write, or abort. | MongoDB driver | No choice here. The staged attempt names its write or its answer. | sandbox_operation_completion::an_attempt_is_answered_only_after_its_abort
    pub async fn finish_terminal(
        &self,
        session: &mut ClientSession,
        staged: Result<StagedEnd<SandboxTerminalWrite>, ApplyError>,
    ) -> Result<TerminalCommit, SandboxStoreError> {
        let answer = match staged {
            Ok(Ok(write)) => {
                let result = self.commit_terminal(session, &write).await?;
                return Ok(TerminalCommit::Sent(result));
            }
            Ok(Err(answer)) => Ok(TerminalCommit::Answered(answer)),
            Err(error) => Err(store_error(error)),
        };
        session.abort_guarded().await.map_err(unavailable)?;
        answer
    }

    /// Commit an applied terminal write and read an unknown commit back.
    // formal: blocked — Send the commit once and read only an unknown one back. | MongoDB driver | Decided by sandbox_transactions::phase_write_rules::phase_next. | sandbox_operation_completion::an_unread_receipt_confirms_no_commit
    async fn commit_terminal(
        &self,
        session: &mut ClientSession,
        write: &SandboxTerminalWrite,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let committed = commit_transaction(session).await;
        match (phase_next(observe_commit(&committed)), committed) {
            (_, CommitOutcome::Committed) => Ok(Confirmed::Applied(())),
            (PhaseNext::ReadBack, CommitOutcome::Unknown(error)) => {
                self.confirm_terminal_commit(session, write, error).await
            }
            (
                _,
                CommitOutcome::Unknown(error)
                | CommitOutcome::Retry(error)
                | CommitOutcome::Failed(error),
            ) => Err(unavailable(error)),
        }
    }
}

// formal: core — Name the operators and the roots of their fields, then refuse the first one that may not run. | sandbox_transactions::operation_completion_rules::terminal_update
pub fn validate_terminal_update(mutation: &Document) -> Result<(), SandboxStoreError> {
    let operators = mutation.iter().map(terminal_operands).collect::<Vec<_>>();
    match terminal_update(&operators) {
        None => Ok(()),
        Some(refusal) => Err(SandboxStoreError::InvalidTransaction(match refusal {
            TerminalUpdateRefusal::Shape => "expected terminal update operators",
            TerminalUpdateRefusal::Operator => "unsupported terminal update operator",
            TerminalUpdateRefusal::Authority => "terminal update alters operation authority",
        })),
    }
}

// formal: blocked — Name one operator and the first segment of each field path. | BSON and str::split | No choice here. The operator rule judges the names. | sandbox_operation_completion::a_terminal_update_keeps_the_authority
fn terminal_operands<'a>((name, fields): (&'a String, &'a Bson)) -> TerminalOperator<'a> {
    TerminalOperator {
        name,
        roots: fields.as_document().map(|fields| {
            fields
                .keys()
                .map(|field| field.split('.').next().unwrap_or_default())
                .collect()
        }),
    }
}
