use super::{AgentStartupClaim, AgentWorkClaimError, MongoSandboxStore};
use crate::store::agent_worker_transaction::startup_transaction::{self, Outcome};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::AgentId;
use std::sync::OnceLock;

use super::claim::guard_error;

// formal: blocked — Settle the numbered claim or confirm its exact unanswered write. | MongoDB transaction and majority read | The existing transaction records the attempted claim and unknown_startup_step selects its postimage and receiver reads. | store::agent_worker_transaction::prepared_open_ready_tests::startup_claim_fence::startup_claim_and_renewal_reconcile_exact_lost_acknowledgements
pub(super) async fn claim(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: &str,
    retry_revision: Option<u64>,
) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
    let observed = OnceLock::new();
    let result = startup_transaction::run(
        store,
        scope.member_instance_id,
        "startup_claim",
        startup_transaction::cutoff(None),
        &(store, scope, candidate, now, retry_revision, &observed),
        |&(store, scope, candidate, now, retry_revision, observed), transaction| {
            Box::pin(async move {
                let claim = store
                    .try_claim_startup(
                        scope,
                        candidate,
                        now,
                        retry_revision,
                        observed,
                        transaction.release(),
                    )
                    .await?;
                let commit = claim.is_some();
                Ok((claim.map(Box::new), commit))
            })
        },
    )
    .await
    .map_err(AgentWorkClaimError::from)?;
    match result.outcome {
        Outcome::Settled(claim) => Ok(claim.map(|claim| *claim)),
        Outcome::Deadline => Err(startup_transaction::deadline_error().into()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error).into()),
        Outcome::Unknown(claim, error) => {
            let written = claim.as_deref().map(|claim| (claim, &claim.lease));
            if startup_transaction::confirm_unknown_startup(
                store,
                written,
                result.operation_time,
                guard_error,
            )
            .await?
            {
                Ok(claim.map(|claim| *claim))
            } else {
                Err(guard_error(error))
            }
        }
    }
}
