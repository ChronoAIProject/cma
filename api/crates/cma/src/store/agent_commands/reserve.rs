use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::credit_admission_rules::command_credit_reservation;
use cma_core_store::agent_commands::command_custody_rules::{
    launch_reservation_admitted, LaunchReservation,
};
use cma_core_store::credit_standing::{CreditPreflight, CreditRead, CreditStart};
use layer2_core::sandbox::agent_io::{
    validate_command_reservation, validate_command_reservation_policy, AdmittedAgentCommand,
    AgentCommand, CommandLedgerError, CommandReservation, CommandReservationResult,
};
use layer2_core::sandbox::lifecycle::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};
use layer2_core::sandbox::{Agent, AgentStatus};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::super::agent_log_integrity::{
    integrity_document, trusted_summary, SemanticCheckpoint, TransactionLogError,
};
use super::super::agents::read_agent;
use super::super::sandbox_mongo::{require_version, signed, MongoSandboxStore};
use super::credit_command_kind::command_kind_for_credit;
use super::{records, ApplyError};
pub(super) use bulk_write::try_ordered_writes;
use bulk_write::{CommandInsert, OrderWrite, ReservationWrites};
use fences::{read_reservation_parent, require_admission_fence};
pub(in crate::store) use guild_turn::guild_turn;
pub(super) use guild_turn::steers_guild_turn;

mod bulk_write;
pub(super) mod direct;
mod direct_snapshot;
pub(super) mod fences;
mod guild_turn;
mod snapshot;
mod snapshot_stages;

#[derive(Clone, Copy)]
pub(super) enum ReservationGuard<'a> {
    Exact,
    Sandbox(u64),
    /// The one command a Guild launch grant admits, with the use to record.
    GuildLaunch(&'a layer2_core::guild_shares::launch::GuildLaunchAdmission),
    RetainedAppend(&'a Agent),
    Control {
        response_fence: &'a mongodb::bson::Document,
        binding: &'a layer2_core::sandbox::agent_io::TargetedControlBinding,
        cancel: Option<&'a mongodb::bson::Document>,
        replacement: Option<&'a CommandReservation>,
        queued: Option<&'a layer2_core::sandbox::agent_io::QueuedInterruptBinding>,
    },
}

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
    apply_reservation(
        store,
        request,
        cause,
        false,
        ReservationGuard::Exact,
        None,
        session,
    )
    .await
    .map(|(result, _)| result)
}

type ReservationResult = (CommandReservationResult, Option<Box<AdmittedAgentCommand>>);

pub(super) async fn apply_guarded(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    guard: ReservationGuard<'_>,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<ReservationResult, ApplyError> {
    apply_reservation(
        store,
        request,
        layer2_core::admission::AdmissionCause::Fresh,
        false,
        guard,
        credit,
        session,
    )
    .await
}

impl MongoSandboxStore {
    /// Stage the first prompt in the session that creates the Starting Agent.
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
        apply_reservation(
            self,
            request,
            cause,
            true,
            ReservationGuard::Exact,
            None,
            tx,
        )
        .await
        .map(|(result, _)| result)
    }
}

pub(super) async fn check_work_credit(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &layer2_core::sandbox::Sandbox,
    preflight: Option<&CreditPreflight>,
) -> Result<(), ApplyError> {
    let cached = CreditPreflight {
        payer: parent.owner.clone(),
        start: CreditStart::Ordinary,
        read: CreditRead::Cached,
    };
    match store
        .check_parent_credit(session, parent, preflight.or(Some(&cached)))
        .await?
    {
        Ok(()) => Ok(()),
        Err(layer2_core::sandbox::store::SandboxStoreError::CreditRestricted) => {
            Err(CommandLedgerError::CreditRestricted.into())
        }
        Err(_) => Err(CommandLedgerError::Unavailable.into()),
    }
}

// formal: blocked — Reserve only under the required launch guard and apply the fresh credit check to the effective command. | MongoDB session and cross-crate rules | Use launch_reservation_admitted and command_credit_reservation over the original request and optional replacement. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::guild_launch_tests::a_turn_begun_for_guild_takes_no_more_input_but_can_be_interrupted
async fn apply_reservation(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    cause: layer2_core::admission::AdmissionCause,
    pending_startup: bool,
    guard: ReservationGuard<'_>,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<ReservationResult, ApplyError> {
    let replacement = match guard {
        ReservationGuard::Control { replacement, .. } => replacement,
        _ => None,
    };
    // A launch grant admits its message through its own guard, and the
    // interrupt of that message's turn as a control whose target was proved
    // to be a turn of the same grant. Its authority reserves nothing else.
    let launch = match guard {
        ReservationGuard::GuildLaunch(admission) => Some(admission),
        _ => None,
    };
    if !launch_reservation_admitted(LaunchReservation {
        launch_guard: launch.is_some(),
        control_guard: matches!(guard, ReservationGuard::Control { .. }),
        queued_target: matches!(
            guard,
            ReservationGuard::Control {
                queued: Some(_),
                ..
            }
        ),
        replacement: replacement.map(|message| message.envelope.has_guild_launch_authority()),
        requested: request.envelope.has_guild_launch_authority(),
        interrupt: request.envelope.command == AgentCommand::Interrupt,
    }) {
        return Err(CommandLedgerError::NotAdmissible.into());
    }
    // A pair has one binding and one authorization snapshot, but the message
    // carries its own continuation, capability, queue slot and budget charge.
    let message = replacement.unwrap_or(request);
    let has_message = matches!(message.envelope.command, AgentCommand::Message { .. });
    store
        .bindings
        .conversation_authority(request.binding.as_ref(), session)
        .await
        .map_err(crate::store::bindings::command_fence_error)?;
    super::super::media_uploads::require_continuation(store, &request.envelope, session).await?;
    if let Some(message) = replacement {
        super::super::media_uploads::require_continuation(store, &message.envelope, session)
            .await?;
    }
    let cause = if message.envelope.continuation.is_some() {
        // The store has proved the original accepted source and parent receipt.
        layer2_core::admission::AdmissionCause::Continuation
    } else {
        cause
    };
    let (agent_row, mut prefetched) = match snapshot::load_initial(
        store,
        request,
        pending_startup,
        replacement,
        session,
    )
    .await?
    {
        snapshot::InitialRead::Existing(existing) => {
            if existing.contains_key("queued_interrupt") {
                return Err(CommandLedgerError::IdempotencyConflict.into());
            }
            return Ok((request.replay(records::read(&existing)?)?, None));
        }
        snapshot::InitialRead::Loaded {
            agent_row,
            prefetched,
        } => (agent_row, prefetched),
    };
    // Already accepted scope/key replay returned above. Controls for accepted
    // turns keep their existing validation; only new messages are closed.
    if has_message && agent_row.contains_key("channel_reuse_cleanup_admission") {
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
    let (parent_row, policy_from_snapshot) = match prefetched.as_mut().and_then(|snap| {
        snap.parent_row
            .take_if(|row| row.get_str("_id").ok() == Some(agent.sandbox_id.as_str()))
    }) {
        Some(row) => (row, true),
        None => (
            store
                .sandboxes
                .find_one(doc! { "_id": agent.sandbox_id.as_str() })
                .session(&mut *session)
                .await?
                .ok_or(CommandLedgerError::NotFound)?,
            false,
        ),
    };
    let sandbox_fence = match guard {
        ReservationGuard::Sandbox(fence) => Some(fence),
        _ => None,
    };
    let parent = read_reservation_parent(&parent_row, sandbox_fence)?;
    match guard {
        ReservationGuard::RetainedAppend(observed) => {
            request.validate_retained_append(observed, &agent, &parent)?;
        }
        _ => validate_command_reservation(request, &agent, &parent)?,
    }
    if let Some(message) = replacement {
        validate_command_reservation(message, &agent, &parent)?;
    }
    // The platform's own notice of changed service access, admitted at a
    // Sandbox fence, reaches whatever turn is running. Nothing else may add
    // input to a turn begun for Guild.
    if !matches!(guard, ReservationGuard::Sandbox(_))
        && steers_guild_turn(store, &agent, &request.envelope.command, session).await?
    {
        return Err(CommandLedgerError::NotAdmissible.into());
    }
    if command_credit_reservation(
        command_kind_for_credit(&request.envelope.command),
        replacement.map(|replacement| command_kind_for_credit(&replacement.envelope.command)),
        pending_startup,
        store.credit_standing().is_some(),
    ) {
        check_work_credit(store, session, &parent, credit).await?;
    }
    if has_message
        && admit(
            AdmissionState::new(parent.status),
            AdmissionRequest::Turn(agent.status),
        ) != AdmissionDecision::Admit
    {
        return Err(CommandLedgerError::NotAdmissible.into());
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
    let policy_row = if policy_from_snapshot {
        prefetched.as_mut().and_then(|snap| snap.policy_row.take())
    } else {
        store
            .resource_policies
            .find_one(doc! { "_id": parent.id.as_str() })
            .session(&mut *session)
            .await?
    };
    let policy = policy_row
        .as_ref()
        .map(super::super::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation_policy(request, &parent, policy.as_ref())?;
    if let Some(message) = replacement {
        validate_command_reservation_policy(message, &parent, policy.as_ref())?;
    }

    // Real writes serialize resource retirement and policy changes against the observation. These
    // additive top-level fences do not change the old aggregate wire records.
    let prefetched_log = prefetched.as_mut().and_then(|snap| snap.log_source.take());
    let log_source = super::super::agent_log_segments::ordinary::source_with_prefetched(
        store.logs(),
        &agent,
        &agent_row,
        prefetched_log,
        session,
    )
    .await
    .map_err(map_integrity_error)?;
    let agent_fence =
        super::super::agent_capacity_recovery::source::envelope_filter(&agent, &agent_row)
            .map_err(|_| CommandLedgerError::Corrupt)?;
    let parent_fence = fences::prepare_parent_fence(
        request,
        fences::ParentFenceContext {
            agent: &agent,
            parent: &parent,
            parent_row: &parent_row,
            policy_row: policy_row.as_ref(),
            pending_startup,
            sandbox_fence,
        },
    )?;

    let waiting = match &prefetched {
        Some(snap) => snap.waiting,
        None => {
            store
                .agent_commands
                .count_documents(snapshot::waiting_filter(agent.id.as_str()))
                .session(&mut *session)
                .await?
        }
    };
    request.require_queue_capacity(waiting)?;
    if let Some(message) = replacement {
        message
            .require_queue_capacity(waiting.checked_add(1).ok_or(CommandLedgerError::Corrupt)?)?;
    }
    if has_message {
        let now = layer2_core::seconds_from_rfc3339(&message.admitted_at)
            .ok_or(CommandLedgerError::Invalid)?;
        let prefetched_settings = prefetched
            .as_mut()
            .and_then(|snap| snap.budget_settings_row.take());
        super::super::budget::reserve_command(
            store,
            &agent,
            message.envelope.command_id.as_str(),
            now,
            cause,
            message.binding.is_some(),
            prefetched_settings,
            session,
        )
        .await?;
    }
    if let Some((turn, expected_answer)) =
        layer2_core::sandbox::agent_io::admission_predecessor(&message.envelope.command)?
    {
        let cursor = expected_answer.map_or(turn, |a| a.answer_sequence);
        if store
            .agent_commands
            .find_one(doc! {
                "agent_id": agent.id.as_str(),
                "record.receipt.event_cursor": { "$gte": cursor as i64 },
                "record.receipt.envelope.command.type": "message",
            })
            .session(&mut *session)
            .await?
            .is_some()
        {
            return Err(CommandLedgerError::NotAdmissible.into());
        }
        let matches_checkpoint = |semantic: &SemanticCheckpoint| match expected_answer {
            Some(answer) => semantic.answer_context() == Some(answer),
            None => semantic.latest_turn() == Some(turn),
        };
        let matches_history = match log_source {
            Some((head, state)) => match expected_answer {
                Some(answer) => {
                    super::super::agent_log_segments::ordinary::answer(
                        store.logs(),
                        &head,
                        &state,
                        session,
                    )
                    .await
                    .map_err(map_integrity_error)?
                        == Some(answer)
                }
                None => state.latest_turn == Some(turn),
            },
            None => match trusted_summary(
                store.logs(),
                &agent,
                &agent_row,
                ScanCaller::CommandAdmission,
                session,
                false,
            )
            .await
            .map_err(map_integrity_error)?
            {
                Some(summary) => summary.semantic().is_some_and(matches_checkpoint),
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
                        store.logs(),
                        &agent,
                        &entries,
                        session,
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
                    matches_checkpoint(&semantic)
                }
            },
        };
        layer2_core::sandbox::agent_io::require_idle_predecessor(&agent, waiting, matches_history)?;
    }
    let command_id_exists = match &prefetched {
        Some(snap) => snap.command_id_exists,
        None => {
            let id = request.envelope.command_id.as_str();
            let filter = match replacement {
                Some(message) => {
                    doc! { "_id": {"$in": [id, message.envelope.command_id.as_str()]} }
                }
                None => doc! { "_id": id },
            };
            store
                .agent_commands
                .find_one(filter)
                .session(&mut *session)
                .await?
                .is_some()
        }
    };
    if command_id_exists
        || replacement
            .is_some_and(|message| message.envelope.command_id == request.envelope.command_id)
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
    let previous = match prefetched.as_mut() {
        Some(snap) => snap.order_row.take(),
        None => {
            store
                .agent_command_orders
                .find_one(doc! { "_id": agent.id.as_str() })
                .session(&mut *session)
                .await?
        }
    };
    let (order, order_write) = next_order(previous, replacement.is_some())?;
    let target_turn = (!matches!(
        request.envelope.command,
        layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
    ))
    .then_some(agent.conversation.active_turn)
    .flatten();
    let record = request.record(order, agent.conversation.last_seq, target_turn)?;
    let mut first = prepare_insert(
        store,
        &agent_row,
        &parent_row,
        request,
        &record,
        pending_startup,
        session,
    )
    .await?;
    let plain_response_fence;
    let response_fence = if let ReservationGuard::Control {
        binding,
        cancel,
        response_fence,
        queued,
        ..
    } = guard
    {
        binding.validate(&record)?;
        first.command.insert(
            "explicit_control",
            crate::store::sandbox_mongo::record_bson(binding)
                .map_err(|_| CommandLedgerError::Corrupt)?,
        );
        if let Some(cancel) = cancel {
            first.command.insert("turn_cancel", cancel.clone());
        }
        if let Some(queued) = queued {
            if cancel.is_none() || replacement.is_none() {
                return Err(CommandLedgerError::Corrupt.into());
            }
            first.command.insert(
                "queued_interrupt",
                crate::store::sandbox_mongo::record_bson(queued)
                    .map_err(|_| CommandLedgerError::Corrupt)?,
            );
        }
        Some(response_fence)
    } else if matches!(guard, ReservationGuard::Exact) {
        plain_response_fence = super::targeted_control::bind_plain_interrupt(
            store, request, &agent, &record, &mut first.command, session,
        )
        .await?;
        plain_response_fence.as_ref()
    } else {
        None
    };
    let (second, message) = if let Some(message) = replacement {
        let record = Box::new(message.record(order + 1, agent.conversation.last_seq, None)?);
        let insert = prepare_insert(
            store,
            &agent_row,
            &parent_row,
            message,
            &record,
            false,
            session,
        )
        .await?;
        (Some(insert), Some(record))
    } else {
        (None, None)
    };
    if let Some(admission) = launch {
        crate::store::guild_launch::start::admit(store, admission, request, session).await?;
    }
    bulk_write::commit_writes(
        store,
        ReservationWrites {
            agent_id: agent.id.as_str(),
            agent_fence,
            parent_fence,
            response_fence,
            order_write,
            first,
            replacement: second,
            direct_claim_doc: None,
            request,
            agent_revision: agent.revision,
            parent_revision: parent.revision,
        },
        session,
    )
    .await?;
    Ok((CommandReservationResult::Created(Box::new(record)), message))
}

fn next_order(
    previous: Option<Document>,
    paired: bool,
) -> Result<(u64, OrderWrite), CommandLedgerError> {
    let count = 1 + i64::from(paired);
    let Some(previous) = previous else {
        return Ok((1, OrderWrite::Insert { order: count }));
    };
    require_version(&previous).map_err(|_| CommandLedgerError::Corrupt)?;
    let previous_order = previous
        .get_i64("last_order")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if previous_order < 1 {
        return Err(CommandLedgerError::Corrupt);
    }
    // One compare-and-set reserves both contiguous orders, including on retry.
    let order = previous_order
        .checked_add(count)
        .ok_or(CommandLedgerError::Corrupt)?;
    Ok((
        previous_order as u64 + 1,
        OrderWrite::Update {
            previous_order,
            order,
        },
    ))
}

async fn prepare_insert(
    store: &MongoSandboxStore,
    agent: &Document,
    parent: &Document,
    request: &CommandReservation,
    record: &AdmittedAgentCommand,
    pending_startup: bool,
    session: &mut ClientSession,
) -> Result<CommandInsert, ApplyError> {
    let audit = match &request.admission_audit {
        Some(evidence) => {
            let audit = layer2_core::sandbox::agent_io::CommandAuthorizationAudit::new(
                record,
                layer2_core::sandbox::agent_io::CommandAuthorizationEffect::Admission,
                vec![evidence.clone()],
            )?;
            Some(super::audit::document(&audit)?)
        }
        None => None,
    };
    let command =
        super::binding::admission_document(store, agent, parent, record, pending_startup, session)
            .await?;
    Ok(CommandInsert { audit, command })
}

fn map_integrity_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
    }
}
