use super::{
    queue_rules::{cancels_at_once, cancels_first_message, FirstMessage},
    record::first_message_waits,
    *,
};
use layer2_core::{agent_ownership::OwnershipCoordinator, sandbox::Agent};

impl AgentCommandService {
    // formal: no decision — Copy the service with the ownership service.
    pub fn with_ownership(
        self: Arc<Self>,
        ownership: Option<Arc<OwnershipCoordinator>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            ownership,
            ..(*self).clone()
        })
    }

    /// Ordinary queued cancellation changes only the ledger. The original
    /// queued Trigger first message also projects terminal Agent history.
    // formal: core — Cancel a queued response, under the ownership of its Agent when the first message needs it. | OwnershipCoordinator and AgentCommandStore | A relayed request keeps the one epoch that its owner has verified. Without an ownership service the store alone decides. Also decided by agent_command_service::queue_rules::cancels_first_message. | agent_command_service::queue_rules::cancels_at_once
    pub(super) async fn cancel_with_projection_owner(
        &self,
        agent: &Agent,
        request: QueuedCancellationReservation,
    ) -> Result<QueuedCancellationOutcome, QueuedCancellationError> {
        let cancel = || self.store.cancel_queued_response(request.clone());
        let Some(ownership) = &self.ownership else {
            return Ok(cancel().await?);
        };
        let first = agent.conversation.first_message.as_ref();
        let bound = first.and_then(|first| first.common_binding.as_ref());
        let receipt = bound.map(|binding| binding.receipt());
        let requires_owner = cancels_first_message(
            first
                .zip(receipt.as_ref())
                .map(|(first, receipt)| FirstMessage {
                    waits: first_message_waits(first.state),
                    command: receipt.envelope.command_id.as_str(),
                    response: receipt.response_id.as_ref().map(|id| id.as_str()),
                }),
            request.target.source_command_id.as_str(),
            request.target.response_id.as_str(),
        );
        let owned = layer2_core::agent_ownership::execution_owner();
        if cancels_at_once(
            requires_owner,
            owned.as_ref().map(|token| token.agent_id.as_str()),
            agent.id.as_str(),
        ) {
            // A relayed request carries the one epoch verified by the receiving
            // owner. The store fences that same epoch in the write transaction.
            return Ok(cancel().await?);
        }
        let authority = ownership
            .acquire(&agent.id)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .ok_or(QueuedCancellationError::OwnerRequired)?;
        Ok(authority
            .run(cancel())
            .await
            .map_err(|_| CommandLedgerError::Unavailable)??)
    }
}
