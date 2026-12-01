use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::work_claim_authority::without_ledger_maintenance;
use layer2_core::sandbox::agent_io::{
    validate_command_reservation, AgentCommand, CommandLedgerError, CommandReservation,
    CommandReservationResult,
};
use layer2_core::sandbox::lifecycle::{
    admit, AdmissionDecision, AdmissionRequest, AdmissionState, AgentStatus, SandboxStatus,
};
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

use super::super::agent_log_integrity::{
    integrity_document, trusted_summary, SemanticCheckpoint, TransactionLogError,
};
use super::super::agents::read_agent;
use super::super::sandbox_mongo::{
    require_version, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::super::sandboxes::read_sandbox;
use super::{records, ApplyError};

pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    session: &mut ClientSession,
) -> Result<CommandReservationResult, ApplyError> {
    apply_with_cause(
        store,
        request,
        layer2_core::admission::AdmissionCause::Fresh,
        session,
    )
    .await
}

pub(in crate::store) async fn apply_with_cause(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    cause: layer2_core::admission::AdmissionCause,
    session: &mut ClientSession,
) -> Result<CommandReservationResult, ApplyError> {
    apply_reservation(store, request, cause, false, None, session).await
}

pub(super) async fn apply_at_sandbox_fence(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    expected_fence: u64,
    session: &mut ClientSession,
) -> Result<CommandReservationResult, ApplyError> {
    apply_reservation(
        store,
        request,
        layer2_core::admission::AdmissionCause::Fresh,
        false,
        Some(expected_fence),
        session,
    )
    .await
}

impl MongoSandboxStore {
    /// Stage the first prompt in the session that creates the Starting Agent.
    #[allow(dead_code, reason = "Published before the C3b startup transaction")]
    pub async fn reserve_startup(
        &self,
        tx: &mut ClientSession,
        request: &CommandReservation,
        cause: layer2_core::admission::AdmissionCause,
    ) -> Result<CommandReservationResult, ApplyError> {
        request.validate()?;
        if !matches!(request.envelope.command, AgentCommand::Message { .. }) {
            return Err(CommandLedgerError::Invalid.into());
        }
        apply_reservation(self, request, cause, true, None, tx).await
    }
}

async fn apply_reservation(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    cause: layer2_core::admission::AdmissionCause,
    pending_startup: bool,
    sandbox_fence: Option<u64>,
    session: &mut ClientSession,
) -> Result<CommandReservationResult, ApplyError> {
    store
        .bindings
        .conversation_authority(request.binding.as_ref(), session)
        .await?;
    super::super::media_uploads::require_continuation(store, &request.envelope, session).await?;
    let cause = if request.envelope.continuation.is_some() {
        // The store has proved the original accepted source and parent receipt.
        layer2_core::admission::AdmissionCause::Continuation
    } else {
        cause
    };
    let agent_id = &request.envelope.agent_id;
    if let Some(existing) = store
        .agent_commands
        .find_one(doc! { "scope": request.scope(), "key_sha256": &request.key_sha256 })
        .session(&mut *session)
        .await?
    {
        if pending_startup {
            super::binding::verify_startup_replay(store, agent_id, &existing, session).await?;
        }
        return Ok(request.replay(records::read(&existing)?)?);
    }
    if let Some(key) = request.envelope.external_event_key() {
        if store
            .agent_commands
            .find_one(doc! { "external_event_key": key })
            .session(&mut *session)
            .await?
            .is_some()
        {
            return Err(CommandLedgerError::IdempotencyConflict.into());
        }
    }
    store.bindings.current_input(request, session).await?;
    let agent_row = store
        .agents
        .find_one(doc! { "_id": agent_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    // Already accepted scope/key replay returned above. Controls for accepted
    // turns keep their existing validation; only new messages are closed.
    if matches!(request.envelope.command, AgentCommand::Message { .. })
        && agent_row.contains_key("channel_reuse_cleanup_admission")
    {
        return Err(CommandLedgerError::NotAdmissible.into());
    }
    let agent = read_agent(&agent_row).map_err(|_| CommandLedgerError::Corrupt)?;
    if pending_startup {
        if agent_row.get_str("status").ok() != Some(AgentStatus::Starting.as_str()) {
            return Err(CommandLedgerError::NotAdmissible.into());
        }
        if store
            .agent_commands
            .find_one(doc! {
                "agent_id": agent.id.as_str(), "status": records::PENDING_STARTUP,
            })
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await?
            .is_some()
        {
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    let parent_row = store
        .sandboxes
        .find_one(doc! { "_id": agent.sandbox_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    if let Some(expected) = sandbox_fence {
        let current = match parent_row.get("op_lease") {
            None | Some(Bson::Null) => 0,
            Some(Bson::Document(lease)) => match lease.get("op_fence") {
                Some(Bson::Int32(value)) if *value > 0 => *value as u64,
                Some(Bson::Int64(value)) if *value > 0 => *value as u64,
                _ => return Err(CommandLedgerError::Corrupt.into()),
            },
            _ => return Err(CommandLedgerError::Corrupt.into()),
        };
        if current != expected {
            return Err(CommandLedgerError::StaleClaim.into());
        }
    }
    let parent = read_sandbox(&parent_row).map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation(request, &agent, &parent)?;
    if matches!(request.envelope.command, AgentCommand::Message { .. }) {
        let status = |row: &mongodb::bson::Document| {
            row.get("status")
                .cloned()
                .ok_or(CommandLedgerError::Corrupt)
        };
        let parent_status: SandboxStatus =
            mongodb::bson::deserialize_from_bson(status(&parent_row)?)
                .map_err(|_| CommandLedgerError::NotAdmissible)?;
        let agent_status: AgentStatus = mongodb::bson::deserialize_from_bson(status(&agent_row)?)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if admit(
            AdmissionState::new(parent_status),
            AdmissionRequest::Turn(agent_status),
        ) != AdmissionDecision::Admit
        {
            return Err(CommandLedgerError::NotAdmissible.into());
        }
    }
    if agent.bootstrap_operation(&parent).is_some() {
        let workspace = store
            .workspaces
            .find_one(doc! {"_id": agent.workspace_id.as_str(),
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false}})
            .session(&mut *session)
            .await?
            .as_ref()
            .map(super::super::workspaces::read_workspace)
            .transpose()
            .map_err(|_| CommandLedgerError::Corrupt)?
            .ok_or(CommandLedgerError::NotAdmissible)?;
        if agent.bootstrap_lineage(&parent, &workspace).is_none() {
            return Err(CommandLedgerError::NotAdmissible.into());
        }
        let fenced = store
            .workspaces
            .update_one(
                doc! {"_id": workspace.id.as_str(),
                "revision": signed(workspace.revision, "bootstrap workspace revision")
                    .map_err(|_| CommandLedgerError::Corrupt)?},
                doc! {"$inc": {"agent_command_admission_fence": 1_i64}},
            )
            .session(&mut *session)
            .await;
        require_admission_fence(
            fenced,
            "bootstrap_workspace_fence",
            request,
            agent.revision,
            parent.revision,
        )?;
    }
    let policy = store
        .resource_policies
        .find_one(doc! { "_id": parent.id.as_str() })
        .session(&mut *session)
        .await?
        .as_ref()
        .map(super::super::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    layer2_core::sandbox::agent_io::validate_command_reservation_policy(
        request,
        &parent,
        policy.as_ref(),
    )?;

    // Real writes serialize resource retirement and policy changes against the observation. These
    // additive top-level fences do not change the old aggregate wire records.
    super::super::agent_log_segments::ordinary::source(store, &agent, &agent_row, session)
        .await
        .map_err(map_integrity_error)?;
    let parent_revision =
        signed(parent.revision, "Sandbox revision").map_err(|_| CommandLedgerError::Corrupt)?;
    let agent_fence =
        super::super::agent_capacity_recovery::source::envelope_filter(&agent, &agent_row)
            .map_err(|_| CommandLedgerError::Corrupt)?;
    let result = store
        .agents
        .update_one(
            agent_fence,
            doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
        )
        .session(&mut *session)
        .await;
    require_admission_fence(
        result,
        "agent_write_fence",
        request,
        agent.revision,
        parent.revision,
    )?;
    let result = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(without_ledger_maintenance(doc! {
                "_id": parent.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": parent_revision,
            })),
            doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
        )
        .session(&mut *session)
        .await;
    require_admission_fence(
        result,
        "sandbox_write_fence",
        request,
        agent.revision,
        parent.revision,
    )?;

    let waiting = store
        .agent_commands
        .count_documents(doc! { "agent_id": agent.id.as_str(), "$or": [
            {"status": {"$in": ["queued", records::ADMITTED, records::PENDING_STARTUP]}},
            {"status": "waiting_action", "channel_admission.execution_hold": "worker_unavailable"},
            {"status": "waiting_action", "channel_control_admission.execution_hold": "worker_unavailable"}
        ] })
        .session(&mut *session)
        .await?;
    if waiting >= u64::from(request.queue_capacity) {
        return Err(CommandLedgerError::QueueFull.into());
    }
    if matches!(request.envelope.command, AgentCommand::Message { .. }) {
        let now = layer2_core::seconds_from_rfc3339(&request.admitted_at)
            .ok_or(CommandLedgerError::Invalid)?;
        super::super::budget::reserve_command(
            store,
            &agent,
            request.envelope.command_id.as_str(),
            now,
            cause,
            request.binding.is_some(),
            session,
        )
        .await?;
    }
    if let Some(expected) =
        layer2_core::sandbox::agent_io::AnswerContext::from_command(&request.envelope.command)?
    {
        if store
            .agent_commands
            .find_one(doc! {
                "agent_id": agent.id.as_str(),
                "record.receipt.event_cursor": { "$gte": expected.answer_sequence as i64 },
                "record.receipt.envelope.command.type": "message",
            })
            .session(&mut *session)
            .await?
            .is_some()
        {
            return Err(CommandLedgerError::NotAdmissible.into());
        }
        let answer = match super::super::agent_log_segments::ordinary::answer(
            store, &agent, &agent_row, session,
        )
        .await
        .map_err(map_integrity_error)?
        {
            Some(answer) => answer,
            None => match trusted_summary(
                store,
                &agent,
                &agent_row,
                ScanCaller::CommandAdmission,
                session,
                false,
            )
            .await
            .map_err(map_integrity_error)?
            {
                Some(summary) => summary
                    .semantic()
                    .and_then(SemanticCheckpoint::answer_context),
                None => {
                    let mut entries = Vec::new();
                    let summary = super::super::agent_log::scan_complete_log_with_session(
                        ScanCaller::CommandAdmission,
                        store,
                        &agent.id,
                        agent.conversation.last_seq,
                        session,
                        |entry| {
                            entries.push(entry);
                            Ok(())
                        },
                    )
                    .await
                    .map_err(map_integrity_error)?;
                    let semantic = crate::store::agent_log_integrity::audit_checkpoint(
                        store, &agent, &entries, session,
                    )
                    .await
                    .map_err(map_integrity_error)?;
                    if !semantic.valid {
                        return Err(ApplyError::Domain(CommandLedgerError::Corrupt));
                    }
                    let integrity =
                        integrity_document(&agent, &summary, agent.revision, semantic.clone())
                            .map_err(|_| ApplyError::Domain(CommandLedgerError::Corrupt))?;
                    let revision = signed(agent.revision, "Agent revision")
                        .map_err(|_| CommandLedgerError::Corrupt)?;
                    let head = signed(agent.conversation.last_seq, "Agent log sequence")
                        .map_err(|_| CommandLedgerError::Corrupt)?;
                    let repaired = store
                        .agents
                        .update_one(
                            doc! {
                                "_id": agent.id.as_str(),
                                "revision": revision,
                                "last_seq": head,
                                "record.conversation.last_seq": head,
                            },
                            doc! { "$set": { "agent_log_integrity_v1": integrity } },
                        )
                        .session(&mut *session)
                        .await;
                    require_admission_fence(
                        repaired,
                        "answer_context_agent_fence",
                        request,
                        agent.revision,
                        parent.revision,
                    )?;
                    semantic.answer_context()
                }
            },
        };
        layer2_core::sandbox::agent_io::require_answer_context(request, &agent, waiting, answer)?;
    }
    if store
        .agent_commands
        .find_one(doc! { "_id": request.envelope.command_id.as_str() })
        .session(&mut *session)
        .await?
        .is_some()
    {
        tracing::info!(agent_hash = %request.admission_agent_hash(),
            condition = "command_id_exists",
            expected_agent_revision = request.expected_agent_revision,
            observed_agent_revision = agent.revision,
            expected_sandbox_revision = request.parent.expected_revision,
            observed_sandbox_revision = parent.revision,
            "Command admission identity refused");
        return Err(CommandLedgerError::Conflict.into());
    }
    let previous = store
        .agent_command_orders
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(&mut *session)
        .await?;
    let order = match previous {
        Some(previous) => {
            require_version(&previous).map_err(|_| CommandLedgerError::Corrupt)?;
            let previous_order = previous
                .get_i64("last_order")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            if previous_order < 1 {
                return Err(CommandLedgerError::Corrupt.into());
            }
            let order = previous_order
                .checked_add(1)
                .ok_or(CommandLedgerError::Corrupt)?;
            let updated = store
                .agent_command_orders
                .update_one(
                    doc! { "_id": agent.id.as_str(), "last_order": previous_order },
                    doc! { "$set": { "last_order": order } },
                )
                .session(&mut *session)
                .await;
            require_admission_fence(
                updated,
                "command_order_fence",
                request,
                agent.revision,
                parent.revision,
            )?;
            order
        }
        None => {
            store.agent_command_orders.insert_one(doc! { "_id": agent.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION, "last_order": 1_i64 }).session(&mut *session).await?;
            1
        }
    };
    let target_turn = (!matches!(
        request.envelope.command,
        layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
    ))
    .then_some(agent.conversation.active_turn)
    .flatten();
    let record = request.record(order as u64, agent.conversation.last_seq, target_turn)?;
    if let Some(evidence) = &request.admission_audit {
        let audit = layer2_core::sandbox::agent_io::CommandAuthorizationAudit::new(
            &record,
            layer2_core::sandbox::agent_io::CommandAuthorizationEffect::Admission,
            vec![evidence.clone()],
        )?;
        super::audit::append(store, &audit, session).await?;
    }
    let document = super::binding::admission_document(
        store,
        &agent_row,
        &parent_row,
        &record,
        pending_startup,
        session,
    )
    .await?;
    store
        .agent_commands
        .insert_one(document)
        .session(session)
        .await?;
    Ok(CommandReservationResult::Created(Box::new(record)))
}

fn map_integrity_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
    }
}

fn require_admission_fence(
    result: mongodb::error::Result<mongodb::results::UpdateResult>,
    condition: &'static str,
    request: &CommandReservation,
    agent_revision: u64,
    sandbox_revision: u64,
) -> Result<(), ApplyError> {
    let (matched, driver_code) = match &result {
        Ok(update) if update.matched_count == 1 => return Ok(()),
        Ok(_) => (Some(false), None),
        Err(error) => (
            None,
            crate::store::member_write_diagnostics::driver_code(error),
        ),
    };
    tracing::info!(
        agent_hash = %request.admission_agent_hash(),
        condition,
        expected_agent_revision = request.expected_agent_revision,
        observed_agent_revision = agent_revision,
        expected_sandbox_revision = request.parent.expected_revision,
        observed_sandbox_revision = sandbox_revision,
        fence_matched = matched,
        driver_code,
        "Command admission write fence refused"
    );
    result?;
    Err(CommandLedgerError::Conflict.into())
}
