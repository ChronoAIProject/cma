//! The settlement of one exact Stop, as the ownership tests drive it.
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use cma_core_store::agent_commands::{
    turn_cancel::read_turn_cancel, turn_cancel_publication::cancel_proof,
};
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{AgentResponseStatus, CommandLedgerError},
        Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentStatus,
    },
};
use mongodb::{bson::doc, ClientSession};

use super::super::{records, ApplyError};
use crate::store::sandbox_mongo::MongoSandboxStore;

pub struct TurnInterruptPublication<'a> {
    pub previous_agent: &'a Agent,
    pub agent_fence: u64,
    pub control_id: &'a AgentCommandId,
    pub cutoff: &'a AgentLogEntry,
}

impl MongoSandboxStore {
    /// Called by the output publisher after confirmed physical cancellation
    /// and the guarded TurnInterrupted/Ready write in this same session.
    pub async fn settle_targeted_interrupt(
        &self,
        tx: &mut ClientSession,
        publication: TurnInterruptPublication<'_>,
    ) -> Result<(), ApplyError> {
        let previous = publication.previous_agent;
        let fence = check_fence(
            &self.agents,
            tx,
            previous.id.as_str(),
            publication.agent_fence,
        )
        .await
        .map_err(records::guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let cutoff = publication.cutoff;
        let AgentLogKind::TurnInterrupted { turn_sequence } = cutoff.kind else {
            return Err(CommandLedgerError::Invalid.into());
        };
        let control_id = publication.control_id.as_str();
        let control_row = self
            .agent_commands
            .find_one(doc! {
                "_id": control_id, "agent_id": previous.id.as_str(),
            })
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let mut control = records::read(&control_row)?;
        let (selected, cancel) =
            read_turn_cancel(&control_row, &control)?.ok_or(CommandLedgerError::Corrupt)?;
        if selected.agent_created_at != previous.created_at
            || selected.turn_sequence != turn_sequence
            || cutoff.agent_id != previous.id
            || cutoff.seq <= previous.conversation.last_seq
            || previous.conversation.active_turn != Some(turn_sequence)
            || previous.conversation.runtime_generation != Some(cancel.runtime_generation)
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let proof = cancel_proof(
            (cancel.operation_key, publication.agent_fence),
            cancel.runtime_generation,
            turn_sequence,
            cutoff,
        )?;
        if let Some(saved) = control_row.get("turn_cancel_outcome") {
            return if control.status == AgentResponseStatus::Completed
                && saved.as_document() == Some(&proof)
            {
                self.core()
                    .require_retained_cutoff(self, &control, &selected, &proof, Some(tx))
                    .await
            } else {
                Err(CommandLedgerError::Conflict.into())
            };
        }
        let agent_row = self
            .agents
            .find_one(doc! {"_id": previous.id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let current = crate::store::agents::read_agent(&agent_row)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if agent_row.get_str("status").ok() != Some(AgentStatus::Ready.as_str())
            || current.created_at != previous.created_at
            || current.sandbox_id != previous.sandbox_id
            || current.owner != previous.owner
            || current.conversation.conversation_id != previous.conversation.conversation_id
            || current.conversation.runtime_generation != previous.conversation.runtime_generation
            || current.conversation.last_seq < cutoff.seq
            || current.conversation.active_turn.is_some()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        // The former reconciler could complete the control on transport
        // delivery alone. Recover only that shape, using the same cutoff and
        // authority checks as a control that is still in progress.
        if control.status.is_terminal() && !can_recover_premature_success(&control, cutoff.seq) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        self.core()
            .require_interrupt_event(self, &agent_row, cutoff, (&mut *tx, false))
            .await?;
        self.core().require_turn_budget(self, previous, tx).await?;
        let source_row = self
            .agent_commands
            .find_one(doc! {"_id": selected.response_command_id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let mut response = records::read(&source_row)?;
        selected.validate_response(&control, &response)?;
        if response.status.is_terminal()
            || response.work.dispatch.as_ref().is_none_or(|dispatch| {
                Some(dispatch.runtime_generation) != previous.conversation.runtime_generation
            })
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        crate::store::budget::settle_owner_stop(self, previous, &cutoff.appended_at, tx).await?;
        self.core()
            .write_cancel_outcome(self, &mut control, &mut response, proof, tx)
            .await
    }
}

fn can_recover_premature_success(
    control: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    cutoff: u64,
) -> bool {
    control.status == AgentResponseStatus::Completed
        && control.work.dispatch.is_some()
        && control
            .work
            .observation
            .as_ref()
            .is_some_and(|observation| {
                observation.event_cursor < cutoff
                    && matches!(
                        observation.delivery,
                        AgentOperationDelivery::WriteConfirmed
                            | AgentOperationDelivery::ExecutionObserved
                    )
            })
}
