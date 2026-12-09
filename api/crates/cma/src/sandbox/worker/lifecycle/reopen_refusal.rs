//! Check current custody before the retained batch receipt can publish.

use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::{AgentReopenOutcome, RestoreAndReopenBatchResponse};
use layer3_adapter::{AdapterError, Result};

use super::reopen_owned::{ReopenAuthority, RetainedAgentPosition, RetainedReopenBatch};

impl RetainedReopenBatch {
    /// The transaction owner supplies current authority from its guarded read.
    /// Renewals may extend custody, and may never change who can publish.
    pub(crate) fn verify(
        self,
        authority: &ReopenAuthority<'_>,
        response: &RestoreAndReopenBatchResponse,
    ) -> Result<Vec<(RetainedAgentPosition, AgentReopenOutcome)>> {
        let current = authority.lease;
        if current.op_fence != self.lease.op_fence {
            return Err(AdapterError::StaleFence {
                current_fence: current.op_fence,
            });
        }
        if current.op_id != self.lease.op_id
            || current.op_kind != self.lease.op_kind
            || current.owner_member != self.lease.owner_member
            || current.phase != self.lease.phase
            || current.deadline_at_ms != self.lease.deadline_at_ms
            || authority.owner_epoch != self.owner_epoch
            || authority.attempt != self.attempt
            || authority.now_ms >= current.lease_until_ms
            || authority.now_ms >= self.attempt.deadline(current)
            || !self.request.provenance.as_ref().is_some_and(|scope| {
                scope.runtime == authority.runtime
                    && scope.originating_fence == authority.originating_fence
            })
        {
            return Err(AdapterError::Rejected(
                "retained reopen lost operation or runtime authority".into(),
            ));
        }
        validate_reopen_batch_receipt(&self.request, response)?;
        Ok(self
            .positions
            .into_iter()
            .zip(response.receipt.agents.iter().cloned())
            .collect())
    }
}
