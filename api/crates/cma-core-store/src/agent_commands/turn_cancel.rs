//! The receipt and outcome of a Stop that was sent to one exact turn.

use std::future::Future;

use layer2_core::{
    ids::{AgentCommandId, SandboxId},
    operation_keys::DeterministicKeyTree,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AdmittedTargetedControl, AgentCommand, AgentOwner,
            AgentResponseStatus, CommandLedgerError, TargetedControlBinding,
        },
        Agent, AgentOperationDelivery, AgentOperationKind,
    },
    seconds_from_rfc3339,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    reconciliation_filter::Reason,
    reconciliation_park::{parked, stop_response_recheck},
    records,
    unfinished_settlement::CommandSettlementEffects,
    ApplyError,
};
use crate::{
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort},
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    cancel_presence, cancel_receipt_holds, outcome_presence, response_state, stop_outcome_holds,
    stop_was_requested, target_state, AgentOperation, CancelPresence, CancelReceipt, CompletedStop,
    CurrentTarget, OutcomePresence, ResponseState, StopCommand, StopOutcome, StopTarget,
    StoredStop, TargetState,
};

const RECEIPT: &str = "turn_cancel";
const OUTCOME: &str = "turn_cancel_outcome";

/// What a Stop needs besides the settlement of its turn.
pub trait TurnCancelEffects: CommandSettlementEffects + Sized {
    type Reads: ReadPort;

    /// The log handles of this application.
    fn agent_logs(&self) -> AgentLogs<'_, Self, Self::Reads>;

    /// Whether the Sandbox row still holds exactly this lifecycle fence.
    fn holds_sandbox_fence<'a>(
        &'a self,
        sandbox: &'a SandboxId,
        fence: u64,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send + 'a;
}

/// The operation and runtime that a verified receipt allows a Stop to end.
pub struct TurnCancelAuthority<'a> {
    pub operation_key: &'a str,
    pub runtime_generation: u64,
}

/// A Stop with its target and its verified receipt.
pub type TurnCancel<'a> = (TargetedControlBinding, TurnCancelAuthority<'a>);

// formal: no decision — Decode the target of a control; an unreadable one is corruption.
pub fn binding(row: &Document) -> Result<Option<TargetedControlBinding>, CommandLedgerError> {
    row.get("explicit_control")
        .map(|value| {
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()
}

// formal: no decision — Read one stored number; any other value is corruption.
fn number(row: &Document, field: &str) -> Result<u64, CommandLedgerError> {
    row.get_i64(field)
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .ok_or(CommandLedgerError::Corrupt)
}

// formal: core — Read the receipt of a Stop with its target. | BSON | A historical control without a receipt has a target only. | agent_commands::turn_cancel::rules::cancel_presence
pub fn read_turn_cancel<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
) -> Result<Option<TurnCancel<'a>>, CommandLedgerError> {
    match cancel_presence(
        row.contains_key(RECEIPT),
        row.contains_key(OUTCOME),
        stop_response_recheck(row).is_some(),
    ) {
        CancelPresence::Without => return Ok(None),
        CancelPresence::Corrupt => return Err(CommandLedgerError::Corrupt),
        CancelPresence::Read => {}
    }
    let binding = binding(row)?.ok_or(CommandLedgerError::Corrupt)?;
    let authority = verified_receipt(row, control, &binding)?;
    Ok(Some((binding, authority)))
}

// formal: core — Verify the receipt of a Stop against its own command and target. | BSON, operation keys and Layer 2 target contract | The target contract decides first. The operation key is derived again from the stored fence. Every mismatch is corruption. | agent_commands::turn_cancel::rules::cancel_receipt_holds
fn verified_receipt<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
    binding: &TargetedControlBinding,
) -> Result<TurnCancelAuthority<'a>, CommandLedgerError> {
    binding.validate(control)?;
    let cancel = row
        .get_document(RECEIPT)
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let envelope = &control.receipt.envelope;
    let receipt = CancelReceipt {
        op_key: cancel.get_str("op_key").ok(),
        deadline: cancel.get_str("deadline").ok(),
        fence: number(cancel, "fence")?,
        turn: number(cancel, "turn_sequence")?,
        generation: number(cancel, "runtime_generation")?,
    };
    let effect = DeterministicKeyTree::new(
        envelope.agent_id.as_str(),
        binding.command_id.as_str(),
        receipt.fence,
    )
    .supervisor_operation_key("cancel_turn");
    let stop = StopCommand {
        interrupt: matches!(envelope.command, AgentCommand::Interrupt),
        op_key: effect.as_str(),
        deadline: &control.queue_deadline,
        turn: binding.turn_sequence,
        dispatched_generation: control
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.runtime_generation),
    };
    if !cancel_receipt_holds(receipt, stop) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(TurnCancelAuthority {
        operation_key: cancel
            .get_str("op_key")
            .map_err(|_| CommandLedgerError::Corrupt)?,
        runtime_generation: receipt.generation,
    })
}

// formal: core — Read the outcome of a completed Stop. | BSON | A completed Stop without an outcome is logged before it is reported as corruption. Also decided by agent_commands::turn_cancel::rules::outcome_presence. | agent_commands::turn_cancel::rules::stop_outcome_holds
fn saved_outcome<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
    (binding, authority): &TurnCancel<'_>,
) -> Result<Option<&'a Document>, CommandLedgerError> {
    let outcome = row.get_document(OUTCOME).ok();
    let completed = control.status == AgentResponseStatus::Completed;
    let outcome = match (
        outcome_presence(completed, row.contains_key(OUTCOME), outcome.is_some()),
        outcome,
    ) {
        (OutcomePresence::Without, _) => return Ok(None),
        (OutcomePresence::Read, Some(outcome)) => outcome,
        (OutcomePresence::Unexpected, _) => return Err(CommandLedgerError::Corrupt),
        (OutcomePresence::Missing | OutcomePresence::Read, _) => {
            tracing::warn!(command_id = %binding.command_id, "Completed Stop Response requires cutoff repair");
            return Err(CommandLedgerError::Corrupt);
        }
    };
    let stored = StopOutcome {
        op_key: outcome.get_str("op_id").ok(),
        fence: number(outcome, "op_fence")?,
        cutoff: number(outcome, "event_cursor")?,
        turn: number(outcome, "turn_sequence")?,
        generation: number(outcome, "runtime_generation")?,
        readable_time: outcome
            .get_str("at")
            .ok()
            .and_then(seconds_from_rfc3339)
            .is_some(),
    };
    let (dispatch, observation) = (&control.work.dispatch, &control.work.observation);
    let stop = CompletedStop {
        op_key: authority.operation_key,
        turn: binding.turn_sequence,
        generation: authority.runtime_generation,
        received_at: control.receipt.event_cursor,
        dispatched_at: dispatch.as_ref().map(|sent| sent.operation_sequence),
        observed_at: observation.as_ref().map(|seen| seen.event_cursor),
    };
    if !stop_outcome_holds(stored, stop) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Some(outcome))
}

/// Check the receipt and outcome of a Stop without another read.
// formal: no decision — Read the receipt, then its outcome, and keep the first error.
pub fn validate_retained_cancel(
    row: &Document,
    control: &AdmittedAgentCommand,
) -> Result<(), CommandLedgerError> {
    if let Some(cancel) = read_turn_cancel(row, control)? {
        saved_outcome(row, control, &cancel)?;
    }
    Ok(())
}

// formal: core — Compare one stored Stop with the last operation of its Agent. | BSON and Layer 2 target contract | An unreadable Stop, or one without a receipt, dispatch or operation, requested nothing. | agent_commands::turn_cancel::rules::stop_was_requested
pub fn matches_requested_stop(
    row: &Document,
    agent: &Agent,
    source: &AdmittedAgentCommand,
    id: &AgentCommandId,
) -> bool {
    let Ok(control) = records::read(row) else {
        return false;
    };
    let Ok(Some((binding, authority))) = read_turn_cancel(row, &control) else {
        return false;
    };
    let (Some(dispatch), Some(operation)) = (&control.work.dispatch, &agent.conversation.operation)
    else {
        return false;
    };
    let stop = StoredStop {
        command_id: binding.command_id.as_str(),
        agent_created_at: &binding.agent_created_at,
        in_progress: control.status == AgentResponseStatus::InProgress,
        own_response: binding.validate_response(&control, source).is_ok(),
        person: control_person(&control),
        settled: row.contains_key(OUTCOME),
        parked: parked(row),
        rechecked: stop_response_recheck(row).is_some(),
        sequence: dispatch.operation_sequence,
        fenced_at: &dispatch.fenced_at,
        turn: dispatch.turn_sequence,
        generation: dispatch.runtime_generation,
        receipt_generation: authority.runtime_generation,
    };
    let last = AgentOperation {
        requested_id: id.as_str(),
        agent_owner: agent.owner.as_str(),
        agent_created_at: &agent.created_at,
        interrupt: operation.intent.kind() == AgentOperationKind::Interrupt,
        confirmed: operation.state == AgentOperationDelivery::WriteConfirmed,
        sequence: operation.sequence,
        fenced_at: &operation.dispatch_fenced_at,
        turn: operation.turn_sequence,
        generation: operation.runtime_generation,
    };
    stop_was_requested(stop, last)
}

// formal: no decision — Name the person who owns this control; an organization is no person.
pub(super) fn control_person(control: &AdmittedAgentCommand) -> Option<&str> {
    match &control.receipt.envelope.owner {
        AgentOwner::Person { subject } => Some(subject.as_str()),
        AgentOwner::Organization { .. } => None,
    }
}

impl CoreStore {
    /// Read the verified receipt of a Stop, and check a completed one against
    /// the message that it interrupted.
    // formal: no decision — Read the receipt, its outcome and the retained cutoff in this order, and keep the first error.
    pub async fn checked_cancel<'a>(
        &self,
        effects: &impl TurnCancelEffects,
        row: &'a Document,
        control: &AdmittedAgentCommand,
        session: Option<&mut ClientSession>,
    ) -> Result<Option<TurnCancel<'a>>, ApplyError> {
        let cancel = read_turn_cancel(row, control)?;
        if let Some(cancel) = &cancel {
            if let Some(outcome) = saved_outcome(row, control, cancel)? {
                self.require_retained_cutoff(effects, control, &cancel.0, outcome, session)
                    .await?;
            }
        }
        Ok(cancel)
    }

    // formal: no decision — Decode a command, then check its Stop, and report a driver failure as unavailable.
    pub async fn read_checked_command(
        &self,
        effects: &impl TurnCancelEffects,
        row: &Document,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let command = records::read(row)?;
        match self.checked_cancel(effects, row, &command, None).await {
            Ok(_) => Ok(command),
            Err(ApplyError::Domain(error)) => Err(error),
            Err(ApplyError::Driver(_)) => Err(CommandLedgerError::Unavailable),
        }
    }

    // formal: no decision — Check the command of a present row and keep an absent one.
    pub async fn read_optional_command(
        &self,
        effects: &impl TurnCancelEffects,
        row: Option<Document>,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        match row {
            Some(row) => self.read_checked_command(effects, &row).await.map(Some),
            None => Ok(None),
        }
    }

    // formal: no decision — Read the control under its request key, check its Stop and then its target, and keep the first error.
    pub async fn read_targeted_control(
        &self,
        effects: &impl TurnCancelEffects,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
        let Some(row) = self
            .command_rows()
            .find_one(doc! { "scope": scope, "key_sha256": key_sha256 })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        else {
            return Ok(None);
        };
        let record = self.read_checked_command(effects, &row).await?;
        let binding = binding(&row)?.ok_or(CommandLedgerError::Corrupt)?;
        binding.validate(&record)?;
        Ok(Some(AdmittedTargetedControl { record, binding }))
    }

    /// Why a Stop can never reach its target again. The loss is irreversible,
    /// so the caller blocks the control and leaves the response, lane and
    /// budget alone.
    // formal: core — Say why a Stop has lost its target, or that it still holds it. | MongoDB driver and Layer 2 target contract | Read the response only for a held target, and validate it against the target first. Also decided by agent_commands::turn_cancel::rules::target_state. | agent_commands::turn_cancel::rules::response_state
    pub async fn lost_cancel_reason(
        &self,
        control: &AdmittedAgentCommand,
        agent: &Agent,
        (binding, authority): &TurnCancel<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<Reason>, ApplyError> {
        let target = StopTarget {
            agent_created_at: &binding.agent_created_at,
            generation: authority.runtime_generation,
            turn: binding.turn_sequence,
        };
        let current = CurrentTarget {
            agent_created_at: &agent.created_at,
            live: agent.status.is_live(),
            generation: agent.conversation.runtime_generation,
            turn: agent.conversation.active_turn,
        };
        match target_state(target, current) {
            TargetState::RuntimeReplaced => return Ok(Some(Reason::StopResponseRuntimeReplaced)),
            TargetState::TurnChanged => return Ok(Some(Reason::StopResponseTurnChanged)),
            TargetState::Held => {}
        }
        let response = self
            .read_command_in_session(&binding.response_command_id, session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        binding.validate_response(control, &response)?;
        let sent_to = response
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.runtime_generation);
        match response_state(
            sent_to,
            authority.runtime_generation,
            response.status.is_terminal(),
        ) {
            ResponseState::Running => Ok(None),
            ResponseState::Settled => Ok(Some(Reason::StopResponseSourceSettled)),
            ResponseState::Corrupt => Err(CommandLedgerError::Corrupt.into()),
        }
    }
}
