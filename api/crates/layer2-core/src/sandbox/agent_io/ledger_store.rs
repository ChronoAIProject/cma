use super::{
    AdmittedAgentCommand, CommandLedgerError, CommandReservation, CommandReservationResult,
};
use crate::ids::{AgentCommandId, AgentResponseId};
use async_trait::async_trait;

#[async_trait]
pub trait AgentCommandStore: Send + Sync {
    /// One transaction admits cancellation and its prioritized new response.
    async fn reserve_interrupting_message(
        &self,
        _request: super::InterruptingMessageReservation,
    ) -> Result<super::AdmittedInterruptingMessage, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Atomically cancel an exact unbound response and retain its effect receipt.
    /// Older stores cannot claim that a cancellation was applied.
    async fn cancel_queued_response(
        &self,
        _request: super::QueuedCancellationReservation,
    ) -> Result<super::QueuedCancellationOutcome, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    async fn edit_queued_input(
        &self,
        _request: super::QueuedInputReservation,
    ) -> Result<super::QueuedInputOutcome, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }
    async fn list_queued_inputs(
        &self,
        _agent_id: &crate::AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Atomic explicit-target admission; older store compositions fail closed.
    async fn reserve_targeted_control(
        &self,
        _request: super::TargetedControlReservation,
    ) -> Result<super::AdmittedTargetedControl, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Recover an exact targeted receipt under a fresh mutation observation.
    /// This never creates work and still fences current resource authority.
    async fn lookup_targeted_control(
        &self,
        _request: super::TargetedControlReservation,
    ) -> Result<Option<super::AdmittedTargetedControl>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Recover an existing receipt, or prove an absent original intent is stale.
    /// Older stores retain lookup semantics and cannot manufacture refusal proof.
    async fn inspect_targeted_control(
        &self,
        request: super::TargetedControlReservation,
    ) -> Result<super::TargetedControlInspection, CommandLedgerError> {
        Ok(match self.lookup_targeted_control(request).await? {
            Some(existing) => super::TargetedControlInspection::Existing(Box::new(existing)),
            None => super::TargetedControlInspection::Missing,
        })
    }

    /// Read the command and its explicit-control binding in one storage read.
    async fn read_control_receipt(
        &self,
        _scope: &str,
        _key_sha256: &str,
    ) -> Result<Option<super::AdmittedTargetedControl>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Read the permanent scope/key index without reserving, changing queue
    /// order or creating a receipt. Unsupported older compositions fail closed.
    async fn get_admitted_command(
        &self,
        _scope: &str,
        _key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Persistence-only permanent external-event lookup. The service must prove
    /// current binding and conversation access before exposing the payload.
    async fn get_external_event_command(
        &self,
        _key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Atomically deduplicate, assign a per-Agent order, check the bounded queue
    /// and retain the receipt. No TTL may silently make an old key reusable.
    /// `KnownAborted` proves an acknowledged pre-commit abort and permits a
    /// bounded refresh. A generic `Conflict` is lookup-only. An uncertain commit must
    /// return `Unavailable` so callers retain the original key for recovery.
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError>;

    /// Reserve fresh input only under the captured Sandbox operation fence.
    /// Zero denotes an absent lease. Matching durable receipts still replay.
    async fn reserve_command_at_sandbox_fence(
        &self,
        _request: CommandReservation,
        _expected_fence: u64,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Persistence only; the calling service must authorize every status read.
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError>;

    /// The review disposition belongs to the exact observed record revision.
    async fn get_command_for_read(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<(AdmittedAgentCommand, bool)>, CommandLedgerError> {
        Ok(self.get_command(id).await?.map(|command| (command, false)))
    }

    /// Read one owner-scoped page of parked response commands from the ledger.
    async fn command_review_page(
        &self,
        _agent: &crate::AgentId,
        _owner: &crate::SubjectId,
        _after: u64,
        _limit: usize,
    ) -> Result<crate::sandbox::store::Page<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Detect an existing mismatch before opening replay. Output reads must
    /// independently verify the binding in their own capture.
    async fn response_source_matches(
        &self,
        _command: &AdmittedAgentCommand,
    ) -> Result<bool, CommandLedgerError> {
        Ok(true)
    }

    /// Persistence-only exact dispatch lookup. Duplicate operation bindings are corrupt.
    async fn get_operation_command(
        &self,
        _agent_id: &crate::AgentId,
        _operation_sequence: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Err(CommandLedgerError::Unavailable)
    }

    /// Resolve the response index only. The service authorizes the associated
    /// resource before exposing any command/response status or receipt.
    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError>;

    /// Whether this command store shares durability with `operation_claims` and
    /// can atomically check and insert a fresh outer claim inside `reserve_command`.
    fn supports_folded_outer_claim(&self) -> bool {
        false
    }
}
