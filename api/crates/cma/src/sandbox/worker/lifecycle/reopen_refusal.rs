//! Check current custody before the retained batch receipt can publish.

use cma_operation_runner::fenced_timeout::revive_rules::{
    retained_reopen_custody, RetainedReopenAttempt, RetainedReopenClaim, RetainedReopenRefusal,
    ReviveReceiverIdentity,
};
use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::{AgentReopenOutcome, RestoreAndReopenBatchResponse, RuntimeIdentity};
use layer3_adapter::{AdapterError, Result};

use super::reopen_owned::{ReopenAttempt, ReopenAuthority, RetainedAgentPosition, RetainedReopenBatch};

// formal: no decision — Carry the attempt variant and its exact rollback deadline.
fn attempt_view(attempt: ReopenAttempt) -> RetainedReopenAttempt {
    match attempt {
        ReopenAttempt::Revive => RetainedReopenAttempt::Revive,
        ReopenAttempt::UpdateTarget => RetainedReopenAttempt::UpdateTarget,
        ReopenAttempt::UpdateRollback { deadline_at_ms } => {
            RetainedReopenAttempt::UpdateRollback(deadline_at_ms)
        }
    }
}

// formal: no decision — Borrow the four original Wire receiver identity fields.
fn receiver_view(runtime: &RuntimeIdentity) -> ReviveReceiverIdentity<'_> {
    ReviveReceiverIdentity {
        sandbox: &runtime.sandbox_id,
        generation: runtime.generation,
        home: &runtime.home_identity,
        boot: &runtime.boot_id,
    }
}

impl RetainedReopenBatch {
    /// The transaction owner supplies current authority from its guarded read.
    /// Renewals may extend custody, and may never change who can publish.
    // formal: open — Complete retained claim qualification precedes the Wire receipt check; the exact receipt and position fold still need their joined rule.
    pub(crate) fn verify(
        self,
        authority: &ReopenAuthority<'_>,
        response: &RestoreAndReopenBatchResponse,
    ) -> Result<Vec<(RetainedAgentPosition, AgentReopenOutcome)>> {
        retained_reopen_custody(
            RetainedReopenClaim {
                lease: &self.lease,
                owner_epoch: self.owner_epoch,
                attempt: attempt_view(self.attempt),
            },
            RetainedReopenClaim {
                lease: authority.lease,
                owner_epoch: authority.owner_epoch,
                attempt: attempt_view(authority.attempt),
            },
            authority.now_ms,
            (
                (authority.originating_fence, receiver_view(&authority.runtime)),
                self.request.provenance.as_ref().map(|scope| {
                    (scope.originating_fence, receiver_view(&scope.runtime))
                }),
            ),
        )
        .map_err(|refusal| match refusal {
            RetainedReopenRefusal::StaleFence(current_fence) => {
                AdapterError::StaleFence { current_fence }
            }
            RetainedReopenRefusal::LostAuthority => {
                AdapterError::Rejected("retained reopen lost operation or runtime authority".into())
            }
        })?;
        validate_reopen_batch_receipt(&self.request, response)?;
        Ok(self
            .positions
            .into_iter()
            .zip(response.receipt.agents.iter().cloned())
            .collect())
    }
}
