//! The command contract on the in-memory store, whose state is still in Layer 2.

use super::*;
use layer2_core::sandbox::store::InMemorySandboxStore;

#[async_trait]
impl AgentCommandStore for InMemorySandboxStore {
    // formal: no decision — Forward to the state of the in-memory store.
    fn supports_queued_interrupt(&self) -> bool {
        InMemorySandboxStore::supports_queued_interrupt(self)
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn reserve_queued_interrupt(
        &self,
        request: QueuedInterruptReservation,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        InMemorySandboxStore::reserve_queued_interrupt(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn reserve_interrupting_message(
        &self,
        request: InterruptingMessageReservation,
    ) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
        InMemorySandboxStore::reserve_interrupting_message(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn edit_queued_input(
        &self,
        request: QueuedInputReservation,
    ) -> Result<QueuedInputOutcome, CommandLedgerError> {
        InMemorySandboxStore::edit_queued_input(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn list_queued_inputs(
        &self,
        agent_id: &AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::list_queued_inputs(self, agent_id).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn command_review_page(
        &self,
        agent: &AgentId,
        owner: &SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::command_review_page(self, agent, owner, after, limit).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn cancel_queued_response(
        &self,
        request: QueuedCancellationReservation,
    ) -> Result<QueuedCancellationOutcome, CommandLedgerError> {
        InMemorySandboxStore::cancel_queued_response(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn reserve_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<AdmittedTargetedControl, CommandLedgerError> {
        InMemorySandboxStore::reserve_targeted_control(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn lookup_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
        InMemorySandboxStore::lookup_targeted_control(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn inspect_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<TargetedControlInspection, CommandLedgerError> {
        InMemorySandboxStore::inspect_targeted_control(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::get_admitted_command(self, scope, key_sha256).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn read_control_receipt(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
        InMemorySandboxStore::read_control_receipt(self, scope, key_sha256).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn get_external_event_command(
        &self,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::get_external_event_command(self, key).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn get_operation_command(
        &self,
        agent_id: &AgentId,
        operation_sequence: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::get_operation_command(self, agent_id, operation_sequence).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::get_response_command(self, id).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        InMemorySandboxStore::reserve_command(self, request).await
    }

    // formal: no decision — Forward to the state of the in-memory store.
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::get_command(self, id).await
    }
}
