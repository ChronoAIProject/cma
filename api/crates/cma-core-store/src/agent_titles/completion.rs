//! Snapshot transactions that publish the title of an Agent.

use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogEntry, AgentTitle, AgentTitleClaim,
        AgentTitleSource, AgentTitleStoreError, Sandbox, SetAgentTitleOutcome, StoredAgentTitle,
    },
    seconds_from_rfc3339,
};
use mongodb::bson::{Document, Timestamp};

use super::{
    attempts::{
        failed_before_commit,
        rules::{title_attempt_next, TitleAttemptNext},
        AttemptEnd,
    },
    publication::TitleGuard,
    write_errors::ApplyError,
    TitleReadPort,
};
use crate::{
    agent_log_segments::{transaction_scope::TransactionScope, writer_commit::Recorded},
    agent_output_telemetry::inherit_commands,
    agent_title_state::mutation::{CompletionProof, TitleMutation, TitleOutcome},
    reconciliation_wait::wait_for_reconciliation,
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{publication::commit_transaction, GuardedTerminal as _},
    CoreStore,
};

mod legacy;
mod reconcile;
#[doc(hidden)]
pub mod rules;
mod segmented;
mod update;

pub use legacy::log_row_failure;
pub use reconcile::completion_mark;
pub use update::{prepare_title, settled_title, CurrentTitle, TitleChange};

use rules::{title_chosen, title_completed, title_request_refusal, TitleRequestRefusal};

/// The row that an automatic title touches under its generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardedRow {
    Sandbox,
    Agent,
}

/// What the publication of a title takes from the application.
pub trait TitleWritePort: TitleReadPort {
    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError>;

    /// Bind a guard to the row that must still hold its generation.
    fn guard_filter(
        id: &str,
        row: GuardedRow,
        guard: TitleGuard,
    ) -> Result<Document, AgentTitleStoreError>;
}

/// The result of one attempt to write a title.
pub(crate) enum TitleWrite {
    /// Nothing was written: the title is settled or the claim no longer holds.
    Settled(TitleOutcome),
    Written(Box<TitleReceipt>),
}

const SUPERSEDED: TitleWrite = TitleWrite::Settled(TitleOutcome::Automatic(false));

/// What a written title reports, and what proves it after a lost commit.
pub(crate) struct TitleReceipt {
    outcome: TitleOutcome,
    evidence: TitleEvidence,
}

pub(crate) enum TitleEvidence {
    Segmented(Box<Recorded>),
    Legacy(Box<LegacyTitle>),
}

/// The rows of a title in a log without segments.
pub(crate) struct LegacyTitle {
    agent: Agent,
    entry: AgentLogEntry,
    stored: StoredAgentTitle,
    proof: CompletionProof,
}

impl CoreStore {
    /// Publish the title of a claim. False means that the claim no longer holds.
    // formal: core — Accept a generated or a fallback title with a valid time and report whether its claim has completed. | Layer 2 claim and title | Check the source, then the time, before the first read. Also decided by title_request_refusal. | agent_titles::completion::rules::title_completed
    pub async fn complete_agent_title<P: TitleWritePort + 'static>(
        &self,
        port: &impl TitleWritePort,
        detached: impl FnOnce() -> P + Send,
        claim: &AgentTitleClaim,
        title: &AgentTitle,
        source: AgentTitleSource,
        set_at: String,
    ) -> Result<bool, AgentTitleStoreError> {
        check_request(Some(source), &set_at)?;
        let mutation = TitleMutation::Automatic {
            claim: claim.clone(),
            title: title.clone(),
            source,
            set_at,
        };
        let outcome = self.write_title(port, detached, &mutation).await?;
        Ok(title_completed(outcome))
    }

    /// Publish the title that a user has chosen.
    // formal: core — Accept a title with a valid time under its own operation token and report whether it was set. | Layer 2 title and SHA-2 digest | The token names the Agent, the title and the time, so a repeated request keeps it. | agent_titles::completion::rules::title_chosen
    pub async fn set_user_agent_title<P: TitleWritePort + 'static>(
        &self,
        port: &impl TitleWritePort,
        detached: impl FnOnce() -> P + Send,
        id: &AgentId,
        title: &AgentTitle,
        set_at: String,
    ) -> Result<SetAgentTitleOutcome, AgentTitleStoreError> {
        check_request(None, &set_at)?;
        let operation_token = format!(
            "agent_title_user_{}",
            layer2_core::profiles::content_digest(&(id, title.as_str(), &set_at))
                .map_err(|_| AgentTitleStoreError::Corrupt)?
        );
        let mutation = TitleMutation::User {
            id: id.clone(),
            title: title.clone(),
            set_at,
            operation_token,
        };
        let outcome = self.write_title(port, detached, &mutation).await?;
        title_chosen(outcome).ok_or(AgentTitleStoreError::Unavailable)
    }

    // formal: core — Write the title in at most five transactions and prove a write whose commit has no known result. | MongoDB client and Tokio task | Each attempt uses its own session. No attempt follows an unknown commit; without an answer the title is unavailable. | agent_titles::attempts::rules::title_attempt_next
    async fn write_title<P: TitleWritePort + 'static>(
        &self,
        port: &impl TitleWritePort,
        detached: impl FnOnce() -> P + Send,
        mutation: &TitleMutation,
    ) -> Result<TitleOutcome, AgentTitleStoreError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let end = self.title_write_attempt(port, mutation).await;
            match title_attempt_next(end) {
                TitleAttemptNext::Settled(outcome) => return Ok(outcome),
                TitleAttemptNext::Committed(receipt) => return Ok(receipt.outcome),
                TitleAttemptNext::Again => {}
                TitleAttemptNext::Prove { written, at } => {
                    return prove_title_write(detached(), written, at).await;
                }
                TitleAttemptNext::Refuse(error) => return Err(error),
                TitleAttemptNext::Unavailable => return Err(AgentTitleStoreError::Unavailable),
            }
        }
        Err(AgentTitleStoreError::Unavailable)
    }

    // formal: blocked — Run one transaction, abort it unless the title was written, and name its end. | Awaited MongoDB driver | The verifier does not see the session; attempts::rules::title_attempt_next decides on each end, and a test loses the answer of a commit. | store::sandbox_mongo_integration_tests::agent_title_tests::title_claim_and_completion_reconcile_ambiguous_majority_commits
    async fn title_write_attempt(
        &self,
        port: &impl TitleWritePort,
        mutation: &TitleMutation,
    ) -> AttemptEnd<TitleOutcome, Box<TitleReceipt>> {
        let mut session = match port.logs().client.start_session().await {
            Ok(session) => session,
            Err(error) => return failed_before_commit(ApplyError::Driver(error)),
        };
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) => return failed_before_commit(ApplyError::Driver(error)),
        };
        let step = segmented::write(self, port, mutation, &mut scope).await;
        let session = scope.release();
        let step = match step {
            Ok(Some(step)) => Ok(step),
            Ok(None) => legacy::write(self, port, mutation, session).await,
            Err(error) => Err(error),
        };
        let receipt = match step {
            Ok(TitleWrite::Written(receipt)) => receipt,
            Ok(TitleWrite::Settled(outcome)) => {
                let _ = session.abort_guarded().await;
                return AttemptEnd::Settled(outcome);
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return failed_before_commit(error);
            }
        };
        let outcome = commit_transaction(session).await;
        AttemptEnd::Sent {
            written: receipt,
            outcome,
            at: session.operation_time(),
        }
    }
}

/// Refuse a title before the first read.
// formal: core — Refuse an automatic title of a user and a time that is not RFC 3339, in this order. | Layer 2 title source and time | Pass the source of an automatic title and whether the time can be read. | agent_titles::completion::rules::title_request_refusal
fn check_request(
    automatic: Option<AgentTitleSource>,
    set_at: &str,
) -> Result<(), AgentTitleStoreError> {
    let timed = seconds_from_rfc3339(set_at).is_some();
    match title_request_refusal(automatic.map(Into::into), timed) {
        None => Ok(()),
        Some(TitleRequestRefusal::UserSource) => Err(AgentTitleStoreError::InvalidClaim),
        Some(TitleRequestRefusal::NoTime) => Err(AgentTitleStoreError::InvalidTimestamp),
    }
}

// formal: blocked — Read the title in a task that outlives the caller and report it only when it stands. | Tokio task | reconcile::title_write_stands decides; a lost or late answer is unavailable. | store::sandbox_mongo_integration_tests::agent_title_tests::title_claim_and_completion_reconcile_ambiguous_majority_commits
async fn prove_title_write(
    port: impl TitleWritePort + 'static,
    receipt: Box<TitleReceipt>,
    at: Timestamp,
) -> Result<TitleOutcome, AgentTitleStoreError> {
    let proof = async move {
        reconcile::title_write_stands(&port, &receipt.evidence, at)
            .await?
            .then_some(receipt.outcome)
            .ok_or(AgentTitleStoreError::Unavailable)
    };
    wait_for_reconciliation("agent title completion", inherit_commands(proof))
        .await
        .map_err(|_| AgentTitleStoreError::Unavailable)?
}
