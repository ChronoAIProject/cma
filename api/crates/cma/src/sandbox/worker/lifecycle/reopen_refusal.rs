//! Check current custody before the retained batch receipt can publish.

use cma_operation_runner::fenced_timeout::revive_rules::{
    retained_reopen_pairs, retained_reopen_verify, ReopenVerification, ReopenVerificationStep,
    RetainedReopenAttempt, RetainedReopenClaim, RetainedReopenRefusal, ReviveReceiverIdentity,
};
use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::{AgentReopenOutcome, RestoreAndReopenBatchResponse, RuntimeIdentity};
use layer3_adapter::{AdapterError, Result};

use super::reopen_owned::{ReopenAttempt, ReopenAuthority, RetainedAgentPosition, RetainedReopenBatch};

// formal: no decision — Carry the attempt variant and its exact rollback deadline.
pub(super) fn attempt_view(attempt: ReopenAttempt) -> RetainedReopenAttempt {
    match attempt {
        ReopenAttempt::Revive => RetainedReopenAttempt::Revive,
        ReopenAttempt::UpdateTarget => RetainedReopenAttempt::UpdateTarget,
        ReopenAttempt::UpdateRollback { deadline_at_ms } => {
            RetainedReopenAttempt::UpdateRollback(deadline_at_ms)
        }
    }
}

// formal: no decision — Borrow the four original Wire receiver identity fields.
pub(super) fn receiver_view(runtime: &RuntimeIdentity) -> ReviveReceiverIdentity<'_> {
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
    // formal: no decision — Project the held claim, hand the original request and receipt to the Wire validator, then copy the exact pairs. | cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_verify | cma_runtime_wire::runtime_bootstrap::reopen_batch_receipt | cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_pairs | sandbox::worker::lifecycle::reopen_owned::tests::retained_publication_preserves_the_original_conversation_and_output_position
    pub(crate) fn verify(
        self,
        authority: &ReopenAuthority<'_>,
        response: &RestoreAndReopenBatchResponse,
    ) -> Result<Vec<(RetainedAgentPosition, AgentReopenOutcome)>> {
        let custody = ReopenVerification::Custody {
            admitted: RetainedReopenClaim {
                lease: &self.lease,
                owner_epoch: self.owner_epoch,
                attempt: attempt_view(self.attempt),
            },
            observed: RetainedReopenClaim {
                lease: authority.lease,
                owner_epoch: authority.owner_epoch,
                attempt: attempt_view(authority.attempt),
            },
            now_ms: authority.now_ms,
            identity: (
                (authority.originating_fence, receiver_view(&authority.runtime)),
                self.request.provenance.as_ref().map(|scope| {
                    (scope.originating_fence, receiver_view(&scope.runtime))
                }),
            ),
        };
        match retained_reopen_verify::<AdapterError>(custody) {
            ReopenVerificationStep::CheckReceipt => {}
            ReopenVerificationStep::Custody(RetainedReopenRefusal::StaleFence(current_fence)) => {
                return Err(AdapterError::StaleFence { current_fence })
            }
            ReopenVerificationStep::Custody(RetainedReopenRefusal::LostAuthority) => {
                return Err(AdapterError::Rejected(
                    "retained reopen lost operation or runtime authority".into(),
                ));
            }
            _ => unreachable!("the claim has just been checked"),
        }
        let receipt = validate_reopen_batch_receipt(&self.request, response);
        match retained_reopen_verify(ReopenVerification::Receipt(receipt)) {
            ReopenVerificationStep::Pair => {}
            ReopenVerificationStep::Receipt(error) => return Err(error.into()),
            _ => unreachable!("the Wire response has just been verified"),
        }
        let pairs = retained_reopen_pairs(&self.positions, &response.receipt.agents);
        Ok(pairs
            .into_iter()
            .map(|(position, outcome)| (position.clone(), outcome.clone()))
            .collect())
    }
}
