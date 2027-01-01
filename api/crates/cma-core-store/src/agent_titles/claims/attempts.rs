//! The bounded transactions of one title claim.

use std::time::SystemTime;

use layer2_core::sandbox::{AgentTitleClaim, AgentTitleClaimRequest, AgentTitleStoreError};
use mongodb::{
    bson::{DateTime, Timestamp},
    Client,
};

use super::{requested_times, TitleClaimStep};
use crate::{
    agent_output_telemetry::inherit_commands,
    agent_titles::{
        attempts::{
            failed_before_commit,
            rules::{title_attempt_next, TitleAttemptNext},
            AttemptEnd,
        },
        completion::TitleWritePort,
        write_errors::ApplyError,
        TitleReadPort,
    },
    reconciliation_wait::wait_for_reconciliation,
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        GuardedTerminal as _,
    },
    CoreStore,
};

impl CoreStore {
    /// Claim the title of one Agent. `detached` gives the readers of a proof that can outlive the caller.
    // formal: core — Claim the title in at most five transactions and prove a claim whose commit has no known result. | MongoDB client and Tokio task | Each attempt uses its own session. No attempt follows an unknown commit; without an answer the claim is unavailable. | agent_titles::attempts::rules::title_attempt_next
    pub async fn acquire_agent_title_claim<R: TitleReadPort + Send + 'static>(
        &self,
        client: &Client,
        port: &impl TitleWritePort,
        detached: impl FnOnce() -> R + Send,
        request: &AgentTitleClaimRequest,
        custody: bool,
        now: SystemTime,
    ) -> Result<Option<AgentTitleClaim>, AgentTitleStoreError> {
        let requested = requested_times(request, now)?;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let end = self
                .title_claim_attempt(client, port, request, custody, requested)
                .await;
            match title_attempt_next(end) {
                TitleAttemptNext::Settled(claim) => return Ok(claim),
                TitleAttemptNext::Committed(claim) => return Ok(Some(claim)),
                TitleAttemptNext::Again => {}
                TitleAttemptNext::Prove { written, at } => {
                    return self.prove_title_claim(detached(), written, at).await;
                }
                TitleAttemptNext::Refuse(error) => return Err(error),
                TitleAttemptNext::Unavailable => return Err(AgentTitleStoreError::Unavailable),
            }
        }
        Err(AgentTitleStoreError::Unavailable)
    }

    // formal: blocked — Run one transaction, abort it unless the claim was written, and name its end. | Awaited MongoDB driver | The verifier does not see the session; attempts::rules::title_attempt_next decides on each end, and a test loses the answer of a commit. | store::sandbox_mongo_integration_tests::agent_title_tests::title_claim_and_completion_reconcile_ambiguous_majority_commits
    async fn title_claim_attempt(
        &self,
        client: &Client,
        port: &impl TitleWritePort,
        request: &AgentTitleClaimRequest,
        custody: bool,
        requested: (DateTime, DateTime),
    ) -> AttemptEnd<Option<AgentTitleClaim>, AgentTitleClaim> {
        let mut session = match client.start_session().await {
            Ok(session) => session,
            Err(error) => return failed_before_commit(ApplyError::Driver(error)),
        };
        if let Err(error) = start_transaction(&mut session).await {
            return failed_before_commit(ApplyError::Driver(error));
        }
        let step = self
            .claim_agent_title(port, request, custody, requested, &mut session)
            .await;
        let claim = match step {
            Ok(TitleClaimStep::Written(claim)) => claim,
            Ok(TitleClaimStep::Settled(claim)) => {
                let _ = session.abort_guarded().await;
                return AttemptEnd::Settled(claim);
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return failed_before_commit(error);
            }
        };
        let outcome = commit_transaction(&mut session).await;
        AttemptEnd::Sent {
            written: claim,
            outcome,
            at: session.operation_time(),
        }
    }

    // formal: blocked — Read the claim in a task that outlives the caller and return it only when it stands. | Tokio task | agent_title_claim_confirmed decides; a lost or late answer is unavailable. | store::sandbox_mongo_integration_tests::agent_title_tests::title_claim_and_completion_reconcile_ambiguous_majority_commits
    async fn prove_title_claim(
        &self,
        readers: impl TitleReadPort + Send + 'static,
        claim: AgentTitleClaim,
        at: Timestamp,
    ) -> Result<Option<AgentTitleClaim>, AgentTitleStoreError> {
        let store = self.clone();
        let proof = async move {
            store
                .agent_title_claim_confirmed(&readers, &claim, at)
                .await?
                .then_some(claim)
                .ok_or(AgentTitleStoreError::Unavailable)
                .map(Some)
        };
        wait_for_reconciliation("agent title claim", inherit_commands(proof))
            .await
            .map_err(|_| AgentTitleStoreError::Unavailable)?
    }
}
