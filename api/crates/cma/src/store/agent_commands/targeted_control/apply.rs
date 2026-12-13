use crate::store::agent_log_telemetry::ScanCaller;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::agent_io::{
    AgentCommand, CommandLedgerError, CommandReservationResult, TargetedControlBinding,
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
use crate::store::sandbox_mongo::{record_bson, signed, MongoSandboxStore};

pub(super) async fn apply(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    mode: Mode,
    session: &mut ClientSession,
) -> Result<(TargetedControlInspection, u64), ApplyError> {
    let (agent, agent_row, parent, output_floor, has_presentation) =
        fences::current(store, request, session)
            .await
            .map_err(|error| trace_rejection(request, "current", error))?;
    let existing = store
        .agent_commands
        .find_one(doc! {
            "scope": request.command.scope(), "key_sha256": &request.command.key_sha256,
        })
        .session(&mut *session)
        .await
        .map_err(|error| trace_rejection(request, "existing_lookup", error.into()))?;
    if let Some(document) = existing {
        let existing = request.replay(records::read(&document)?, binding(&document)?)?;
        super::checked_cancel(store, &document, &existing.record, Some(&mut *session)).await?;
        let response = store
            .agent_commands
            .find_one(doc! { "_id": existing.binding.response_command_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(|error| trace_rejection(request, "existing_response", error.into()))?
            .as_ref()
            .map(records::read)
            .transpose()?
            .ok_or(CommandLedgerError::Corrupt)?;
        existing
            .binding
            .validate_response(&existing.record, &response)?;
        fences::resources(store, request, &agent, &agent_row, &parent, false, session).await?;
        return Ok((
            TargetedControlInspection::Existing(Box::new(existing)),
            agent.revision,
        ));
    }
    let expected = request.command.expected_agent_revision;
    let output_advanced =
        output_floor.is_some_and(|floor| (floor..agent.revision).contains(&expected));
    let permanently_stale = expected < agent.revision && !output_advanced;
    if mode == Mode::Lookup || (mode == Mode::Inspect && !permanently_stale) {
        // Inspection is a provisional affirmative observation. Preserve its own
        // presentation interval across this fence increment; reserve proves it again.
        fences::resources(
            store,
            request,
            &agent,
            &agent_row,
            &parent,
            mode == Mode::Inspect
                && has_presentation
                && (output_advanced || expected == agent.revision),
            session,
        )
        .await?;
        return Ok((
            if mode == Mode::Inspect && output_advanced {
                TargetedControlInspection::MissingAfterOutputAdvance
            } else {
                TargetedControlInspection::Missing
            },
            agent.revision,
        ));
    }
    let response_row = store
        .agent_commands
        .find_one(doc! { "response_id": request.target.response_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(|error| trace_rejection(request, "response_lookup", error.into()))?
        .ok_or(CommandLedgerError::NotFound)?;
    let response = records::read(&response_row)?;
    if mode == Mode::Inspect {
        request.validate_source(&agent, &response)?;
        // This successful outcome is returned only after commit. Writing the
        // current resources conflicts with any in-flight older admission;
        // the monotonically newer Agent revision then rules out later admission.
        fences::resources(store, request, &agent, &agent_row, &parent, false, session).await?;
        return Ok((TargetedControlInspection::NotAdmitted, agent.revision));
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
            store,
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
    let cancel_fence = fences::response(store, &response, &response_row, session)
        .await
        .map_err(|error| trace_rejection(request, "response_fence", error))?;
    // The generic helper supplies current policy/resource writes, queue order,
    // bounded capacity, admission audit and ordinary v1 insertion in this session.
    // The live target and its output advance were proved in this snapshot.
    // Keep the original revision in the targeted intent and its receipt.
    let mut command = request.command.clone();
    command.expected_agent_revision = agent.revision;
    let cancel_deadline = if matches!(command.envelope.command, AgentCommand::Interrupt) {
        use layer2_core::{rfc3339_at, seconds_from_rfc3339};
        use std::time::{Duration, UNIX_EPOCH};
        let admitted =
            seconds_from_rfc3339(&command.admitted_at).ok_or(CommandLedgerError::Invalid)?;
        let existing =
            seconds_from_rfc3339(&command.queue_deadline).ok_or(CommandLedgerError::Invalid)?;
        let limit = admitted
            .checked_add(MajorOpKind::Turn.hard_deadline().as_secs())
            .ok_or(CommandLedgerError::Invalid)?;
        if limit < existing {
            command.queue_deadline = rfc3339_at(
                UNIX_EPOCH
                    .checked_add(Duration::from_secs(limit))
                    .ok_or(CommandLedgerError::Invalid)?,
            );
        }
        Some(command.queue_deadline.as_str())
    } else {
        None
    };
    let CommandReservationResult::Created(record) = reserve::apply(store, &command, session)
        .await
        .map_err(|error| trace_rejection(request, "command_reservation", error))?
    else {
        return Err(CommandLedgerError::IdempotencyConflict.into());
    };
    let result = request.bind(*record, &response)?;
    let revision = signed(result.record.revision, "command revision")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let sidecar = record_bson(&result.binding).map_err(|_| CommandLedgerError::Corrupt)?;
    let mut fields = doc! { "explicit_control": sidecar };
    if let Some(deadline) = cancel_deadline {
        let dispatch = response
            .work
            .dispatch
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let effect = DeterministicKeyTree::new(
            agent.id.as_str(),
            result.binding.command_id.as_str(),
            cancel_fence,
        )
        .supervisor_operation_key("cancel_turn");
        fields.insert("turn_cancel", doc! {
            "op_key": effect.as_str(),
            "fence": signed(cancel_fence, "cancel fence").map_err(|_| CommandLedgerError::Corrupt)?,
            "turn_sequence": signed(dispatch.turn_sequence, "cancel turn").map_err(|_| CommandLedgerError::Corrupt)?,
            "runtime_generation": signed(dispatch.runtime_generation, "cancel generation")
                .map_err(|_| CommandLedgerError::Corrupt)?,
            "deadline": deadline,
        });
    }
    let changed = store.agent_commands.update_one(
        doc! { "_id": result.binding.command_id.as_str(), "revision": revision, "explicit_control": { "$exists": false } },
        doc! { "$set": fields },
    ).session(&mut *session).await
        .map_err(|error| trace_rejection(request, "sidecar", error.into()))?;
    if changed.matched_count != 1 {
        return Err(trace_rejection(
            request,
            "sidecar",
            CommandLedgerError::Conflict.into(),
        ));
    }
    if cancel_deadline.is_some() {
        super::require_live_cancel(&result.record)?;
    }
    Ok((
        TargetedControlInspection::Existing(Box::new(result)),
        agent.revision,
    ))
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
