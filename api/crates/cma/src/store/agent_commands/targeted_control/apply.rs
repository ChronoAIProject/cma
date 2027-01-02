use crate::store::agent_log_telemetry::ScanCaller;
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedTargetedControl, AgentCommand, CommandLedgerError,
    CommandReservation, CommandReservationResult, QueuedInterruptBinding, TargetedControlBinding,
    TargetedControlInspection, TargetedControlReservation,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::PendingAgentApprovals;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{records, reserve, ApplyError};
use super::{fences, trace_rejection, Mode};
use crate::store::agent_log::scan_complete_log_with_session;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};

pub(super) async fn apply(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    mode: Mode,
    replacement: Option<&CommandReservation>,
    queued: Option<&QueuedInterruptBinding>,
    credit: Option<&CreditPreflight>,
    stop: Option<super::credit_stop::StopFence<'_>>,
    session: &mut ClientSession,
) -> Result<(TargetedControlInspection, Option<Box<AdmittedAgentCommand>>), ApplyError> {
    let (agent, agent_row, parent, output_floor, has_presentation, commands) =
        fences::current(store, request, session)
            .await
            .map_err(|error| trace_rejection(request, "current", error))?;
    if let Some(document) = commands.existing {
        // Recovery inspects the control before replaying the entire pair.
        // Only a reservation must prove the specific source operation.
        if mode == Mode::Reserve && queued.is_some() != document.contains_key("queued_interrupt") {
            return Err(CommandLedgerError::IdempotencyConflict.into());
        }
        let existing = request.replay(records::read(&document)?, binding(&document)?)?;
        super::checked_cancel(store, &document, &existing.record, Some(&mut *session)).await?;
        let response = commands
            .response
            .as_ref()
            .map(records::read)
            .transpose()?
            .ok_or(CommandLedgerError::Corrupt)?;
        existing
            .binding
            .validate_response(&existing.record, &response)?;
        fences::resources(store, request, &agent, &agent_row, &parent, session).await?;
        return Ok((
            TargetedControlInspection::Existing(Box::new(existing)),
            None,
        ));
    }
    let expected = request.command.expected_agent_revision;
    let output_advanced =
        output_floor.is_some_and(|floor| (floor..agent.revision).contains(&expected));
    let permanently_stale = expected < agent.revision && !output_advanced;
    if mode == Mode::Lookup || (mode == Mode::Inspect && !permanently_stale) {
        // A provisional observation of the same turn grants no authority.
        // Reservation rechecks the proof and fences both resources atomically.
        let provisional = mode == Mode::Inspect
            && has_presentation
            && (output_advanced || expected == agent.revision);
        if !provisional {
            fences::resources(store, request, &agent, &agent_row, &parent, session).await?;
        }
        return Ok((
            if mode == Mode::Inspect && output_advanced {
                TargetedControlInspection::MissingAfterOutputAdvance
            } else {
                TargetedControlInspection::Missing
            },
            None,
        ));
    }
    let response_row = commands.response.ok_or(CommandLedgerError::NotFound)?;
    let response = records::read(&response_row)?;
    if mode == Mode::Inspect {
        request.validate_source(&agent, &response)?;
        // This successful outcome is returned only after commit. Writing the
        // current resources conflicts with any in-flight older admission;
        // the monotonically newer Agent revision then rules out later admission.
        fences::resources(store, request, &agent, &agent_row, &parent, session).await?;
        return Ok((TargetedControlInspection::NotAdmitted, None));
    }
    super::checked_cancel(store, &response_row, &response, Some(&mut *session)).await?;
    request
        .validate_target_with_output_advance(&agent, &response, output_advanced)
        .map_err(|error| trace_rejection(request, "target", error.into()))?;
    if matches!(request.command.envelope.command, AgentCommand::Interrupt)
        && response
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.runtime_generation)
            != agent.conversation.runtime_generation
    {
        return Err(trace_rejection(
            request,
            "target_generation",
            CommandLedgerError::StaleClaim.into(),
        ));
    }
    if let AgentCommand::AnswerApproval { approval_id, .. } = &request.command.envelope.command {
        let projected = crate::store::agent_log_segments::ordinary::approval(
            store.logs(),
            &agent,
            approval_id,
            session,
        )
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        })?;
        let entries = if let Some(entry) = projected {
            entry.into_iter().collect()
        } else {
            let mut pending = PendingAgentApprovals::default();
            scan_complete_log_with_session(
                ScanCaller::CommandAdmission,
                store,
                &agent.id,
                agent.conversation.last_seq,
                session,
                |entry| {
                    pending.observe(&entry);
                    Ok(())
                },
            )
            .await
            .map_err(|error| match error {
                TransactionLogError::Domain(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
                TransactionLogError::Driver(error) => ApplyError::Driver(error),
            })?;
            pending.into_entries()
        };
        request.validate_approval(&entries)?;
    }
    let (cancel_fence, response_fence) = fences::response(&response, &response_row)
        .map_err(|error| trace_rejection(request, "response_fence", error))?;
    // The generic helper supplies current policy/resource writes, queue order,
    // bounded capacity, admission audit and ordinary v1 insertion in this session.
    // The live target and its output advance were proved in this snapshot.
    // Keep the original revision in the targeted intent and its receipt.
    let mut command = request.command.clone();
    command.expected_agent_revision = agent.revision;
    let cancel_deadline = if matches!(command.envelope.command, AgentCommand::Interrupt) {
        // Charge execution from this first reservation, after the live target
        // check. Replays above keep both timestamps from the committed record.
        let admitted = std::time::SystemTime::now();
        command.admitted_at = layer2_core::rfc3339_at(admitted);
        if command.queue_deadline <= command.admitted_at {
            return Err(CommandLedgerError::Conflict.into());
        }
        let limit = layer2_core::rfc3339_at(admitted + MajorOpKind::Turn.hard_deadline());
        command.queue_deadline = command.queue_deadline.min(limit);
        Some(command.queue_deadline.as_str())
    } else {
        None
    };
    let replacement = replacement.map(|message| {
        let mut message = Box::new(message.clone());
        message.expected_agent_revision = agent.revision;
        message.admitted_at.clone_from(&command.admitted_at);
        message
    });
    let binding = request.binding_for(&command.envelope.command_id, &response)?;
    let mut cancel = cancel_deadline
        .map(|deadline| cancel_document(&agent, &binding, &response, cancel_fence, deadline))
        .transpose()?;
    if let Some(stop) = stop {
        if !stop.fence(store, &parent, session).await? {
            return Ok((TargetedControlInspection::NotAdmitted, None));
        }
        cancel
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?
            .insert("credit_stop", stop.retained(&request.command.policy)?);
    }
    let guard = reserve::ReservationGuard::Control {
        response_fence: &response_fence,
        binding: &binding,
        cancel: cancel.as_ref(),
        replacement: replacement.as_deref(),
        queued,
    };
    let (CommandReservationResult::Created(record), message) =
        reserve::apply_guarded(store, &command, guard, credit, session)
            .await
            .map_err(|error| trace_rejection(request, "command_reservation", error))?
    else {
        return Err(CommandLedgerError::IdempotencyConflict.into());
    };
    binding.validate_response(&record, &response)?;
    let result = AdmittedTargetedControl {
        record: *record,
        binding,
    };
    if cancel_deadline.is_some() {
        super::require_live_cancel(&result.record)?;
    }
    Ok((
        TargetedControlInspection::Existing(Box::new(result)),
        message,
    ))
}

// formal: blocked — Render the existing targeted cancellation receipt from the original response dispatch. | MongoDB BSON and key derivation | Both ordinary and explicit Stop admission use this exact encoder. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::plain_stop_tests::plain_stop_keeps_the_admitted_response_and_turn
pub(super) fn cancel_document(
    agent: &layer2_core::sandbox::Agent,
    binding: &TargetedControlBinding,
    response: &AdmittedAgentCommand,
    cancel_fence: u64,
    deadline: &str,
) -> Result<Document, CommandLedgerError> {
    let dispatch = response
        .work
        .dispatch
        .as_ref()
        .ok_or(CommandLedgerError::Corrupt)?;
    let effect =
        DeterministicKeyTree::new(agent.id.as_str(), binding.command_id.as_str(), cancel_fence)
            .supervisor_operation_key("cancel_turn");
    Ok(doc! {
        "op_key": effect.as_str(),
        "fence": signed(cancel_fence, "cancel fence").map_err(|_| CommandLedgerError::Corrupt)?,
        "turn_sequence": signed(dispatch.turn_sequence, "cancel turn").map_err(|_| CommandLedgerError::Corrupt)?,
        "runtime_generation": signed(dispatch.runtime_generation, "cancel generation")
            .map_err(|_| CommandLedgerError::Corrupt)?,
        "deadline": deadline,
    })
}

pub(in crate::store::agent_commands) fn binding(
    document: &Document,
) -> Result<Option<TargetedControlBinding>, CommandLedgerError> {
    document
        .get("explicit_control")
        .map(|value| {
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()
}

pub(super) fn validate_cancel_receipt<'a>(
    document: &'a Document,
    record: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    binding: &TargetedControlBinding,
) -> Result<Option<super::TurnCancelAuthority<'a>>, CommandLedgerError> {
    let Some(value) = document.get("turn_cancel") else {
        // The historical control receipt has the target binding only.
        return Ok(None);
    };
    binding.validate(record)?;
    let cancel = value.as_document().ok_or(CommandLedgerError::Corrupt)?;
    let positive = |field| {
        cancel
            .get_i64(field)
            .ok()
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or(CommandLedgerError::Corrupt)
    };
    let fence = positive("fence")?;
    let generation = positive("runtime_generation")?;
    let effect = DeterministicKeyTree::new(
        record.receipt.envelope.agent_id.as_str(),
        binding.command_id.as_str(),
        fence,
    )
    .supervisor_operation_key("cancel_turn");
    if !matches!(record.receipt.envelope.command, AgentCommand::Interrupt)
        || positive("turn_sequence")? != binding.turn_sequence
        || cancel.get_str("deadline").ok() != Some(record.queue_deadline.as_str())
        || cancel.get_str("op_key").ok() != Some(effect.as_str())
        || record
            .work
            .dispatch
            .as_ref()
            .is_some_and(|dispatch| dispatch.runtime_generation != generation)
    {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Some(super::TurnCancelAuthority {
        operation_key: cancel
            .get_str("op_key")
            .map_err(|_| CommandLedgerError::Corrupt)?,
        runtime_generation: generation,
    }))
}
