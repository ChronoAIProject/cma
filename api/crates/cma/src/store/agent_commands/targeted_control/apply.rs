use crate::store::agent_log_telemetry::ScanCaller;
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::ids::AgentCommandId;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::agent_io::{
    AgentCommand, AgentResponseStatus, CommandLedgerError, CommandReservationResult,
    TargetedControlBinding, TargetedControlInspection, TargetedControlReservation,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, PendingAgentApprovals};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{lane_records, records, reserve, worker_apply, ApplyError};
use super::{fences, trace_rejection, Mode};
use crate::store::agent_log::scan_complete_log_with_session;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::sandbox_mongo::{record_bson, signed, MongoSandboxStore};

pub struct TurnInterruptPublication<'a> {
    pub previous_agent: &'a Agent,
    pub agent_fence: u64,
    pub control_id: &'a AgentCommandId,
    pub cutoff: &'a AgentLogEntry,
}

impl MongoSandboxStore {
    /// Settle the exact turn captured before Op 6, after its interruption and
    /// the Paused Agent have been staged in the caller's transaction.
    #[allow(dead_code, reason = "Published before the B3 pause transaction")]
    pub async fn settle_pause_turn(
        &self,
        tx: &mut ClientSession,
        pause: &ActiveOpLease,
        previous: &Agent,
        agent_fence: u64,
        cutoff: &AgentLogEntry,
    ) -> Result<(), ApplyError> {
        let AgentLogKind::TurnInterrupted { turn_sequence } = cutoff.kind else {
            return Err(CommandLedgerError::Invalid.into());
        };
        let generation = previous
            .conversation
            .runtime_generation
            .ok_or(CommandLedgerError::StaleClaim)?;
        if pause.op_kind != MajorOpKind::PauseSandbox
            || cutoff.agent_id != previous.id
            || cutoff.seq <= previous.conversation.last_seq
            || previous.conversation.active_turn != Some(turn_sequence)
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        for (collection, id, fence) in [
            (
                &self.sandboxes,
                previous.sandbox_id.as_str(),
                pause.op_fence,
            ),
            (&self.agents, previous.id.as_str(), agent_fence),
        ] {
            if check_fence(collection, tx, id, fence)
                .await
                .map_err(records::guard_error)?
                != FenceCheck::Current
            {
                return Err(CommandLedgerError::StaleClaim.into());
            }
        }
        let pause_kind = record_bson(&pause.op_kind).map_err(|_| CommandLedgerError::Corrupt)?;
        let parent = self
            .sandboxes
            .find_one(doc! {
                "_id": previous.sandbox_id.as_str(), "status": SandboxStatus::Pausing.as_str(),
                "op_lease.op_id": &pause.op_id, "op_lease.op_kind": pause_kind,
            })
            .projection(doc! {"_id": 1})
            .session(&mut *tx)
            .await?;
        if parent.is_none() {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let row = self
            .agents
            .find_one(doc! {"_id": previous.id.as_str(), "status": AgentStatus::Paused.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        let paused =
            crate::store::agents::read_agent(&row).map_err(|_| CommandLedgerError::Corrupt)?;
        if paused.created_at != previous.created_at
            || paused.sandbox_id != previous.sandbox_id
            || paused.owner != previous.owner
            || paused.conversation.conversation_id != previous.conversation.conversation_id
            || paused.conversation.runtime_generation != previous.conversation.runtime_generation
            || paused.conversation.active_turn.is_some()
            || paused.conversation.last_seq < cutoff.seq
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_interrupt_event(self, &row, cutoff, tx).await?;
        records::require_interrupted_turn_budget(self, previous, tx).await?;
        let generation =
            signed(generation, "runtime generation").map_err(|_| CommandLedgerError::Invalid)?;
        let turn_sequence =
            signed(turn_sequence, "turn sequence").map_err(|_| CommandLedgerError::Invalid)?;
        let proof = doc! {
            "op_id": &pause.op_id,
            "op_fence": signed(agent_fence, "Agent fence").map_err(|_| CommandLedgerError::Invalid)?,
            "pause_fence": signed(pause.op_fence, "pause fence").map_err(|_| CommandLedgerError::Invalid)?,
            "event_cursor": signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?,
            "runtime_generation": generation,
            "turn_sequence": turn_sequence,
            "at": &cutoff.appended_at,
        };
        let mut rows = self
            .agent_commands
            .find(doc! {
                "agent_id": previous.id.as_str(),
                "record.receipt.envelope.command.type": "message",
                "record.work.dispatch.turn_sequence": turn_sequence,
                "record.work.dispatch.runtime_generation": generation,
            })
            .limit(2)
            .session(&mut *tx)
            .await?;
        let command = rows.next(&mut *tx).await.transpose()?;
        if rows.next(&mut *tx).await.transpose()?.is_some() {
            return Err(CommandLedgerError::Conflict.into());
        }
        if let Some(row) = command {
            let mut command = records::read(&row)?;
            if command.status.is_terminal() {
                if row.get_document("interruption").ok() != Some(&proof) {
                    return Err(CommandLedgerError::Conflict.into());
                }
            } else {
                if command.work.dispatch.as_ref().is_none_or(|dispatch| {
                    dispatch.operation_sequence > previous.conversation.last_seq
                }) {
                    return Err(CommandLedgerError::Conflict.into());
                }
                let id = previous.id.as_str();
                let lane = self
                    .agent_command_orders
                    .find_one(doc! {"_id": id})
                    .session(&mut *tx)
                    .await?
                    .ok_or(CommandLedgerError::Corrupt)?;
                let mut lane = lane_records::read(&lane, id)?;
                if command.receipt.agent_order > lane.last_order {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                records::interrupt(self, &mut command, &proof, tx).await?;
                if lane.lease.as_ref().is_some_and(|lease| {
                    lease.claim.command_id == command.receipt.envelope.command_id
                }) {
                    lane.lease = None;
                    let updated = self
                        .agent_command_orders
                        .update_one(
                            doc! {"_id": id},
                            doc! {"$set": lane_records::fields(&lane)?},
                        )
                        .session(&mut *tx)
                        .await?;
                    if updated.matched_count != 1 {
                        return Err(CommandLedgerError::Conflict.into());
                    }
                }
            }
        }
        // Legacy turns can have a held turn budget without a command row.
        super::super::super::budget::settle_owner_stop(self, previous, &cutoff.appended_at, tx)
            .await?;
        Ok(())
    }

    /// Called by the output publisher after confirmed physical cancellation
    /// and the guarded TurnInterrupted/Ready write in this same session.
    #[allow(dead_code, reason = "Published before the C6 output transaction")]
    pub async fn settle_targeted_interrupt(
        &self,
        tx: &mut ClientSession,
        publication: super::TurnInterruptPublication<'_>,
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
        let selected = binding(&control_row)?.ok_or(CommandLedgerError::Corrupt)?;
        validate_cancel_receipt(&control_row, &control, &selected)?;
        let cancel = control_row
            .get_document("turn_cancel")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let generation = cancel
            .get_i64("runtime_generation")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if selected.turn_sequence != turn_sequence
            || cutoff.agent_id != previous.id
            || cutoff.seq <= previous.conversation.last_seq
            || previous.conversation.active_turn != Some(turn_sequence)
            || previous.conversation.runtime_generation != u64::try_from(generation).ok()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let proof = doc! {
            "op_id": cancel.get_str("op_key").map_err(|_| CommandLedgerError::Corrupt)?,
            "op_fence": signed(publication.agent_fence, "Agent fence").map_err(|_| CommandLedgerError::Invalid)?,
            "event_cursor": signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?,
            "runtime_generation": generation,
            "turn_sequence": signed(turn_sequence, "turn sequence").map_err(|_| CommandLedgerError::Invalid)?,
            "at": &cutoff.appended_at,
        };
        if control.status == AgentResponseStatus::Completed {
            return if control_row.get_document("turn_cancel_outcome").ok() == Some(&proof) {
                Ok(())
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
            || control.status.is_terminal()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_interrupt_event(self, &agent_row, cutoff, tx).await?;
        records::require_interrupted_turn_budget(self, previous, tx).await?;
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
        let lane_row = self
            .agent_command_orders
            .find_one(doc! {"_id": previous.id.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&lane_row, previous.id.as_str())?;
        if lane.lease.as_ref().is_some_and(|lease| {
            lease.claim.command_id == selected.command_id
                || lease.claim.command_id == selected.response_command_id
        }) {
            lane.lease = None;
        }
        records::interrupt(self, &mut response, &proof, tx).await?;
        super::super::super::budget::settle_owner_stop(self, previous, &cutoff.appended_at, tx)
            .await?;
        let revision = control.revision;
        control.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        control.status = AgentResponseStatus::Completed;
        control.work.lease = None;
        worker_apply::write(self, &control, revision, &lane, tx).await?;
        let updated = self
            .agent_commands
            .update_one(
                doc! {"_id": control_id, "turn_cancel_outcome": {"$exists": false}},
                doc! {"$set": {"turn_cancel_outcome": proof}},
            )
            .session(tx)
            .await?;
        if updated.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
}

async fn require_interrupt_event(
    store: &MongoSandboxStore,
    agent: &Document,
    cutoff: &AgentLogEntry,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    use crate::store::agent_log_segments::{read_format, read_head, visit_range, LogRange};
    let segmented = read_format(agent)
        .map_err(|_| CommandLedgerError::Corrupt)?
        .is_some();
    let matches = if segmented {
        let head = read_head(store, agent, tx, false)
            .await
            .map_err(log_error)?;
        let mut found = false;
        visit_range(
            store,
            &head,
            LogRange {
                after: cutoff.seq - 1,
                through: cutoff.seq,
                limit: 1,
            },
            tx,
            false,
            |entry| {
                found = &entry == cutoff;
                Ok(())
            },
        )
        .await
        .map_err(log_error)?;
        found
    } else {
        let sequence =
            signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?;
        let row = store
            .agent_log
            .find_one(doc! {"agent_id": cutoff.agent_id.as_str(), "seq": sequence})
            .session(tx)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        crate::store::agent_log::read_entry(&row).map_err(|_| CommandLedgerError::Corrupt)?
            == *cutoff
    };
    if !matches {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(_) => CommandLedgerError::Corrupt.into(),
    }
}

pub(super) async fn apply(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    mode: Mode,
    session: &mut ClientSession,
) -> Result<TargetedControlInspection, ApplyError> {
    let (agent, parent, output_floor) = fences::current(store, request, session)
        .await
        .map_err(|error| trace_rejection(request, "current", error))?;
    let existing = store
        .agent_commands
        .find_one(doc! {
            "scope": request.command.scope(), "key_sha256": &request.command.key_sha256,
        })
        .session(&mut *session)
        .await
        .map_err(|error| trace_rejection(request, "existing_lookup", error.into()))?
        .as_ref()
        .map(|document| {
            let retained = request.replay(records::read(document)?, binding(document)?)?;
            validate_cancel_receipt(document, &retained.record, &retained.binding)?;
            Ok::<_, CommandLedgerError>(retained)
        })
        .transpose()?;
    if let Some(existing) = existing {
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
        fences::resources(store, request, &agent, &parent, session).await?;
        return Ok(TargetedControlInspection::Existing(Box::new(existing)));
    }
    let expected = request.command.expected_agent_revision;
    let output_advanced =
        output_floor.is_some_and(|floor| (floor..agent.revision).contains(&expected));
    let permanently_stale = expected < agent.revision && !output_advanced;
    if mode == Mode::Lookup || (mode == Mode::Inspect && !permanently_stale) {
        fences::resources(store, request, &agent, &parent, session).await?;
        return Ok(if mode == Mode::Inspect && output_advanced {
            TargetedControlInspection::MissingAfterOutputAdvance
        } else {
            TargetedControlInspection::Missing
        });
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
        fences::resources(store, request, &agent, &parent, session).await?;
        return Ok(TargetedControlInspection::NotAdmitted);
    }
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
        Some(command.queue_deadline.clone())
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
    Ok(TargetedControlInspection::Existing(Box::new(result)))
}

pub(super) fn binding(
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

pub(super) fn validate_cancel_receipt(
    document: &Document,
    record: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    binding: &TargetedControlBinding,
) -> Result<(), CommandLedgerError> {
    let Some(value) = document.get("turn_cancel") else {
        // The historical control receipt has the target binding only.
        return Ok(());
    };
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
    Ok(())
}
