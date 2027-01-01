//! Publish a started Agent in one transaction, and read its receipt back after an unknown commit.
use futures_util::future::BoxFuture;
use layer2_core::{
    profiles::SkillRef,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady, SandboxStoreError},
        Agent, ResolvedAgentSkill, Sandbox,
    },
    seconds_from_rfc3339,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};

use super::{
    startup_ready::{
        invalid, ready_state,
        rules::{write_refusal, ReadyAnswer},
        valid_ready_proof, FinishSteps, ReadyState,
    },
    startup_source::{StartupSnapshot, StartupSource},
    startup_write::StartupReadyWrite,
};
use crate::{
    agent_log_segments::transaction_scope::TransactionScope,
    agent_stop_evidence::rules::required_value,
    guarded::{GuardedWriteError, TransitionOutcome},
    transaction_terminal::GuardedTerminal as _,
    CoreStore,
};

pub mod rules;
use rules::{publication_committed, ready_asked, reread_answer};

/// The claim of a startup with what its runtime proved.
pub type ClaimedOpen<'a> = (&'a AgentStartupClaim, &'a AgentStartupReady);

/// Read and hold everything that a publication builds on.
pub type ReadSource<S> = for<'a> fn(
    &'a S,
    ClaimedOpen<'a>,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<StartupSource, GuardedWriteError>>;

/// Write the ready Agent with its log.
pub type WriteReady<S> =
    for<'a, 's> fn(
        &'a S,
        StartupReadyWrite<'a>,
        &'a mut TransactionScope<'s>,
    ) -> BoxFuture<'a, Result<TransitionOutcome, GuardedWriteError>>;

/// A started Agent whose sign-in requests are over.
pub struct SignedIn<'a> {
    pub sandbox: &'a Sandbox,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub lease: &'a ActiveOpLease,
}

/// Record that an Agent became ready without another sign-in request.
pub type EndSignIn<S> = for<'a, 's> fn(
    &'a S,
    SignedIn<'a>,
    &'a mut TransactionScope<'s>,
) -> BoxFuture<'a, Result<(), GuardedWriteError>>;

/// Answer a claim from the receipt of its stored Agent.
pub type ReadReceipt<S> =
    for<'a> fn(
        &'a S,
        ClaimedOpen<'a>,
        (&'a Document, &'a Agent),
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<AgentStartupPublication, GuardedWriteError>>;

/// What the application adds to the publication of a started Agent.
pub struct ReadySteps<S> {
    pub read_source: ReadSource<S>,
    /// The application's rule for the skills that a startup may use.
    pub check_skills: fn(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), String>,
    pub write: WriteReady<S>,
    pub end_sign_in: EndSignIn<S>,
    pub finish: FinishSteps<S>,
}

/// How the application reads a started Agent after a commit without an answer.
pub struct RereadSteps<S> {
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_receipt: ReadReceipt<S>,
}

/// Refuse a publication without the open of its claim or without a readable time.
// formal: core — Refuse a publication that its own open and time do not ask for. | Layer 2 error and time text | Also decided by agent_worker_transaction::startup_ready::rules::ready_proved. | agent_worker_transaction::startup_publication::rules::ready_asked
pub fn require_ready_request(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &str,
) -> Result<(), SandboxStoreError> {
    if ready_asked(valid_ready_proof(claim, proof), seconds_from_rfc3339(at)) {
        Ok(())
    } else {
        Err(SandboxStoreError::InvalidTransaction(
            "invalid Agent startup proof",
        ))
    }
}

impl CoreStore {
    /// Write the whole publication of a started Agent in the caller's transaction.
    ///
    /// The second part says whether the caller commits. A refusal leaves nothing to commit.
    // formal: core — Write the Agent, its sign-in, its Worktree and its event in this order, and commit only after the release of the lease. | MongoDB driver, BSON and typed records | The first refusal ends the publication with its own answer. Also decided by agent_worker_transaction::startup_ready::rules::write_refusal. | agent_worker_transaction::startup_publication::rules::publication_committed
    pub async fn publish_ready<S: Sync>(
        &self,
        (store, steps): (&S, &ReadySteps<S>),
        (claim, proof): ClaimedOpen<'_>,
        at: &str,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(AgentStartupPublication, bool), GuardedWriteError> {
        let refused = |answer| Ok((answer, publication_committed(None)));
        let source = (steps.read_source)(store, (claim, proof), scope.session()).await?;
        let StartupSnapshot {
            row,
            current,
            hierarchy,
        } = match source {
            StartupSource::Fresh(snapshot) => *snapshot,
            StartupSource::Refused(answer) => return refused(answer),
        };
        let worktree = &hierarchy.worktree;
        let source = (&row, &current, worktree);
        let ready = ready_state(source, claim, proof, at, steps.check_skills)?;
        let Some(ready) = ready else {
            return refused(ReadyAnswer::Superseded.into());
        };
        let ReadyState {
            next,
            tree,
            logs,
            receipt,
            attachment,
            at,
        } = ready;
        let write = StartupReadyWrite {
            row: &row,
            current: &current,
            next: &next,
            logs: &logs,
            receipt,
            attachment,
            claim,
        };
        let written = (steps.write)(store, write, scope).await?;
        if let Some(answer) = write_refusal(written) {
            return refused(answer.into());
        }
        let signed_in = SignedIn {
            sandbox: &hierarchy.sandbox,
            current: &current,
            next: &next,
            lease: &claim.lease,
        };
        (steps.end_sign_in)(store, signed_in, scope).await?;
        let (finish, written) = ((store, &steps.finish), (&next, &tree, at.as_str()));
        let ended = self
            .finish_startup(finish, claim, worktree, written, scope.session())
            .await?;
        Ok((ended.into(), publication_committed(Some(ended))))
    }

    /// What the stored rows say about a publication whose commit had no answer.
    // formal: core — An unreadable receipt leaves the startup unresolved. | MongoDB driver and log output | The failure is reported to the log. | agent_worker_transaction::startup_publication::rules::reread_answer
    pub async fn reread_ready<S: Sync>(
        &self,
        source: (&S, &RereadSteps<S>),
        (claim, proof): ClaimedOpen<'_>,
    ) -> AgentStartupPublication {
        let read = self.stored_ready(source, (claim, proof)).await;
        if let Err(error) = &read {
            tracing::warn!(
                target: "cma::store::agent_worker_transaction::prepared_replay",
                agent_id = %claim.agent.id,
                fence = claim.lease.op_fence,
                error = %error,
                "Agent startup publication readback was unresolved"
            );
        }
        reread_answer(read, ReadyAnswer::Unresolved.into())
    }

    /// Read the receipt in one snapshot and end its transaction before the answer counts.
    // formal: no decision — Open the snapshot, read the receipt in it, and abort it whatever was read.
    async fn stored_ready<S: Sync>(
        &self,
        source: (&S, &RereadSteps<S>),
        claimed: ClaimedOpen<'_>,
    ) -> Result<AgentStartupPublication, GuardedWriteError> {
        let client = self.database().client();
        let mut session = client.start_session().await?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .await?;
        let read = self.receipt_answer(source, claimed, &mut session).await;
        session.abort_guarded().await?;
        read
    }

    // formal: core — Ask the fence first, then the stored row, then its receipt. A missing row leaves the startup unresolved. | MongoDB driver and BSON | Also decided by agent_worker_transaction::startup_ready::rules::fence_refusal. | agent_stop_evidence::rules::required_value
    async fn receipt_answer<S: Sync>(
        &self,
        (store, steps): (&S, &RereadSteps<S>),
        (claim, proof): ClaimedOpen<'_>,
        session: &mut ClientSession,
    ) -> Result<AgentStartupPublication, GuardedWriteError> {
        if let Some(refused) = self.startup_fenced_out(claim, session).await? {
            return Ok(refused);
        }
        let row = self
            .agents()
            .find_one(doc! {"_id": claim.agent.id.as_str()})
            .session(&mut *session)
            .await?;
        let row = match required_value(row, ReadyAnswer::Unresolved) {
            Ok(row) => row,
            Err(unresolved) => return Ok(unresolved.into()),
        };
        let current = (steps.read_agent)(&row).map_err(invalid)?;
        (steps.read_receipt)(store, (claim, proof), (&row, &current), session).await
    }
}
