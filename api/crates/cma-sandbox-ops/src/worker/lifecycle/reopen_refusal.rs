//! Check current custody before the retained batch receipt can publish.

use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::{AgentReopenOutcome, RestoreAndReopenBatchResponse};
use layer3_adapter::{AdapterError, Result};

use super::reopen_owned::{ReopenAuthority, RetainedAgentPosition, RetainedReopenBatch};
use super::reopen_rules::{
    reopen_attempt_policy, reopen_custody, reopen_provenance_matches, ReopenClaim, ReopenCustody,
    ReopenReceiver,
};

impl RetainedReopenBatch {
    /// The transaction owner supplies current authority from its guarded read.
    /// Renewals may extend custody, and may never change who can publish.
    #[expect(
        clippy::result_large_err,
        reason = "Preserve the legacy adapter contract"
    )]
    // formal: blocked — Pair the sealed Agent positions with a current receipt. | legacy lease and wire RuntimeIdentity, validate_reopen_batch_receipt and Vec zip | reopen_custody gives stale fence precedence and qualifies the exact live leg before wire verification. | retained_reopen_retries_the_admitted_key_across_takeover
    pub(crate) fn verify(
        self,
        authority: &ReopenAuthority<'_>,
        response: &RestoreAndReopenBatchResponse,
    ) -> Result<Vec<(RetainedAgentPosition, AgentReopenOutcome)>> {
        let current = authority.lease;
        let (_, _, deadline) = reopen_attempt_policy(self.attempt, current.deadline_at_ms);
        match reopen_custody(
            ReopenClaim {
                fence: self.lease.op_fence,
                operation_id: &self.lease.op_id,
                owner: &self.lease.owner_member,
                deadline_ms: self.lease.deadline_at_ms,
                epoch: self.owner_epoch,
            },
            ReopenClaim {
                fence: current.op_fence,
                operation_id: &current.op_id,
                owner: &current.owner_member,
                deadline_ms: current.deadline_at_ms,
                epoch: authority.owner_epoch,
            },
            current.op_kind == self.lease.op_kind
                && current.phase == self.lease.phase
                && authority.attempt == self.attempt,
            reopen_provenance_matches(
                self.request
                    .provenance
                    .as_ref()
                    .map(|scope| ReopenReceiver {
                        sandbox: &scope.runtime.sandbox_id,
                        generation: scope.runtime.generation,
                        home: &scope.runtime.home_identity,
                        boot: &scope.runtime.boot_id,
                        originating_fence: scope.originating_fence,
                    }),
                ReopenReceiver {
                    sandbox: &authority.runtime.sandbox_id,
                    generation: authority.runtime.generation,
                    home: &authority.runtime.home_identity,
                    boot: &authority.runtime.boot_id,
                    originating_fence: authority.originating_fence,
                },
            ),
            authority.now_ms,
            current.lease_until_ms,
            deadline,
        ) {
            ReopenCustody::StaleFence(current_fence) => {
                return Err(AdapterError::StaleFence { current_fence });
            }
            ReopenCustody::Changed => {
                return Err(AdapterError::Rejected(
                    "retained reopen lost operation or runtime authority".into(),
                ));
            }
            ReopenCustody::Current => {}
        }
        validate_reopen_batch_receipt(&self.request, response)?;
        Ok(self
            .positions
            .into_iter()
            .zip(response.receipt.agents.iter().cloned())
            .collect())
    }
}
