use async_trait::async_trait;

use crate::ids::AgentCommandId;
use crate::sandbox::agent_io::{
    validate_command_reservation, AdmittedAgentCommand, AgentCommandStore, AgentOwner,
    AgentResponseStatus, CommandLedgerError, CommandReservation, CommandReservationResult,
};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::{InMemorySandboxStore, SandboxStoreError};
use crate::sandbox::{Agent, AgentStatus};

use super::State;

#[cfg(test)]
mod workspace_delete_tests;

/// Interrupt commands under the Workspace removal candidate's executing Delete
/// lease and sealed conversation head, before publishing the Agent tombstone.
pub(super) fn settle_workspace_delete_commands(
    state: &mut State,
    agent: &Agent,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let current = state
        .agents
        .get(&agent.id)
        .ok_or(SandboxStoreError::NotFound)?;
    let cutoff = agent.conversation.last_seq;
    if crate::seconds_from_rfc3339(at).is_none()
        || lease.op_kind != MajorOpKind::DeleteAgent
        || lease.phase != OpExecPhase::Executing
        || lease.op_id.is_empty()
        || lease.op_fence == 0
        || current.operation_lease() != Some(lease)
        || agent.operation_lease() != Some(lease)
        || current.operation_fence() != lease.op_fence
        || agent.operation_fence() != lease.op_fence
        || current.status != AgentStatus::Deleting
        || agent.status != AgentStatus::Deleting
        || current.owner != agent.owner
        || current.sandbox_id != agent.sandbox_id
        || current.workspace_id != agent.workspace_id
        || current.worktree_id != agent.worktree_id
        || current.creation_key != agent.creation_key
        || current.created_at != agent.created_at
        || agent.conversation.active_turn.is_some()
        || !agent.conversation.queued_messages.is_empty()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let tail = state.agent_logs.get(&agent.id).and_then(|log| log.last());
    if tail.map_or(0, |entry| entry.seq) != cutoff
        || tail.is_some_and(|entry| entry.agent_id != agent.id)
        || cutoff < current.conversation.last_seq
        || (current.conversation.active_turn.is_some() && cutoff == current.conversation.last_seq)
    {
        return Err(SandboxStoreError::SequenceConflict);
    }

    let lane = state.agent_command_orders.get(&agent.id);
    let mut settled = Vec::new();
    for (id, command) in &state.agent_commands {
        let envelope = &command.receipt.envelope;
        if envelope.agent_id != agent.id || command.status.is_terminal() {
            continue;
        }
        let owner = match &envelope.owner {
            AgentOwner::Person { subject } | AgentOwner::Organization { subject } => subject,
        };
        if owner != &agent.owner
            || id != &envelope.command_id
            || lane.is_none_or(|lane| command.receipt.agent_order > lane.last_order)
        {
            return Err(SandboxStoreError::Corrupt(
                "Workspace Delete command lineage is inconsistent".into(),
            ));
        }
        if command.receipt.event_cursor > cutoff
            || command
                .work
                .dispatch
                .as_ref()
                .is_some_and(|dispatch| dispatch.operation_sequence > cutoff)
        {
            return Err(SandboxStoreError::Conflict);
        }
        command
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut interrupted = command.clone();
        interrupted.revision = command
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxStoreError::Corrupt("command revision overflow".into()))?;
        interrupted.status = AgentResponseStatus::Cancelled;
        interrupted.work.lease = None;
        interrupted.work.failure = None;
        settled.push((id.clone(), interrupted));
    }

    if let Some(lane) = state.agent_command_orders.get_mut(&agent.id) {
        if lane
            .lease
            .as_ref()
            .is_some_and(|lease| settled.iter().any(|(id, _)| id == &lease.claim.command_id))
        {
            lane.lease = None;
        }
    }
    state.agent_commands.extend(settled);
    Ok(())
}

#[async_trait]
impl AgentCommandStore for InMemorySandboxStore {
    fn supports_queued_interrupt(&self) -> bool {
        true
    }

    async fn reserve_queued_interrupt(
        &self,
        request: crate::sandbox::agent_io::QueuedInterruptReservation,
    ) -> Result<crate::sandbox::agent_io::AdmittedQueuedInterrupt, CommandLedgerError> {
        super::queued_interrupts::reserve(self, request)
    }

    async fn reserve_interrupting_message(
        &self,
        request: crate::sandbox::agent_io::InterruptingMessageReservation,
    ) -> Result<crate::sandbox::agent_io::AdmittedInterruptingMessage, CommandLedgerError> {
        super::interrupting_messages::reserve(self, request)
    }

    async fn edit_queued_input(
        &self,
        request: crate::sandbox::agent_io::QueuedInputReservation,
    ) -> Result<crate::sandbox::agent_io::QueuedInputOutcome, CommandLedgerError> {
        super::queued_inputs::apply(self, request)
    }
    async fn list_queued_inputs(
        &self,
        agent_id: &crate::AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        let state = self.lock();
        let mut records: Vec<_> = state
            .agent_commands
            .values()
            .filter(|record| {
                &record.receipt.envelope.agent_id == agent_id
                    && crate::sandbox::agent_io::queued_cancellation_eligible(record)
                    && crate::sandbox::agent_io::queued_input_editable_actor(record)
            })
            .cloned()
            .collect();
        records.sort_by_key(|record| record.receipt.agent_order);
        if records.len() > crate::sandbox::agent_io::MAX_COMMAND_QUEUE_CAPACITY as usize {
            return Err(CommandLedgerError::Corrupt);
        }
        for record in &records {
            record.validate()?;
        }
        Ok(records)
    }

    #[cfg(feature = "test-support")]
    async fn command_review_page(
        &self,
        _agent: &crate::AgentId,
        _owner: &crate::SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<crate::sandbox::store::Page<AdmittedAgentCommand>, CommandLedgerError> {
        if after > i64::MAX as u64
            || !(1..=crate::sandbox::agent_io::MAX_COMMAND_REVIEW_PAGE).contains(&limit)
        {
            return Err(CommandLedgerError::Invalid);
        }
        // The test store has no retained reconciliation park records. Mongo
        // contract tests cover the projection of real parked commands.
        Ok(crate::sandbox::store::Page {
            items: Vec::new(),
            next: None,
        })
    }

    async fn cancel_queued_response(
        &self,
        request: crate::sandbox::agent_io::QueuedCancellationReservation,
    ) -> Result<crate::sandbox::agent_io::QueuedCancellationOutcome, CommandLedgerError> {
        super::queued_cancellations::apply(self, request)
    }

    async fn reserve_targeted_control(
        &self,
        request: crate::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<crate::sandbox::agent_io::AdmittedTargetedControl, CommandLedgerError> {
        super::targeted_controls::apply(self, request, true)?.ok_or(CommandLedgerError::Corrupt)
    }

    async fn lookup_targeted_control(
        &self,
        request: crate::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<Option<crate::sandbox::agent_io::AdmittedTargetedControl>, CommandLedgerError> {
        super::targeted_controls::apply(self, request, false)
    }

    async fn inspect_targeted_control(
        &self,
        request: crate::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<crate::sandbox::agent_io::TargetedControlInspection, CommandLedgerError> {
        super::targeted_controls::inspect(self, request)
    }

    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let state = self.lock();
        let Some(id) = state
            .agent_command_keys
            .get(&(scope.into(), key_sha256.into()))
        else {
            return Ok(None);
        };
        let record = state
            .agent_commands
            .get(id)
            .ok_or(CommandLedgerError::Corrupt)?;
        record.validate()?;
        if record.scope() != scope || record.key_sha256 != key_sha256 {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(Some(record.clone()))
    }

    async fn read_control_receipt(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<crate::sandbox::agent_io::AdmittedTargetedControl>, CommandLedgerError> {
        use crate::sandbox::agent_io::AdmittedTargetedControl;

        let state = self.lock();
        let Some(id) = state
            .agent_command_keys
            .get(&(scope.into(), key_sha256.into()))
        else {
            return Ok(None);
        };
        let record = state
            .agent_commands
            .get(id)
            .ok_or(CommandLedgerError::Corrupt)?;
        let binding = state
            .targeted_controls
            .get(id)
            .ok_or(CommandLedgerError::Corrupt)?;
        binding.validate(record)?;
        Ok(Some(AdmittedTargetedControl {
            record: record.clone(),
            binding: binding.clone(),
        }))
    }

    async fn get_external_event_command(
        &self,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let state = self.lock();
        let mut matches = state
            .agent_commands
            .values()
            .filter(|record| record.receipt.envelope.external_event_key().as_deref() == Some(key));
        let record = matches.next().cloned();
        if matches.next().is_some() {
            return Err(CommandLedgerError::Corrupt);
        }
        if let Some(record) = &record {
            record.validate()?;
        }
        Ok(record)
    }

    async fn get_operation_command(
        &self,
        agent_id: &crate::AgentId,
        operation_sequence: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let state = self.lock();
        let mut matches = state.agent_commands.values().filter(|record| {
            &record.receipt.envelope.agent_id == agent_id
                && record
                    .work
                    .dispatch
                    .as_ref()
                    .is_some_and(|dispatch| dispatch.operation_sequence == operation_sequence)
        });
        let record = matches.next().cloned();
        if matches.next().is_some() {
            return Err(CommandLedgerError::Corrupt);
        }
        if let Some(record) = &record {
            record.validate()?;
        }
        Ok(record)
    }

    async fn get_response_command(
        &self,
        id: &crate::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let state = self.lock();
        let mut matches = state
            .agent_commands
            .values()
            .filter(|command| command.receipt.response_id.as_ref() == Some(id));
        let record = matches.next().cloned();
        if matches.next().is_some() {
            return Err(CommandLedgerError::Corrupt);
        }
        if let Some(record) = &record {
            record.validate()?;
        }
        Ok(record)
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        request.require_non_channel()?;
        request.validate()?;
        let mut state = self.lock();
        reserve(&mut state, &request)
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let record = self.lock().agent_commands.get(id).cloned();
        if let Some(record) = &record {
            record.validate()?;
        }
        Ok(record)
    }
}

/// Shared locked insertion; targeted admission stages a candidate before publishing.
pub(super) fn reserve(
    state: &mut super::super::State,
    request: &CommandReservation,
) -> Result<CommandReservationResult, CommandLedgerError> {
    reserve_record(state, request, ReservationUse::Ordinary)
}

pub(super) fn reserve_for_startup(
    state: &mut State,
    request: &CommandReservation,
) -> Result<CommandReservationResult, CommandLedgerError> {
    reserve_record(state, request, ReservationUse::Startup)
}

enum ReservationUse {
    Ordinary,
    Startup,
}

fn reserve_record(
    state: &mut State,
    request: &CommandReservation,
    purpose: ReservationUse,
) -> Result<CommandReservationResult, CommandLedgerError> {
    request.require_current_authority()?;
    // Only the launch grant's own admission, which this store does not
    // offer, may reserve a command under a grant.
    if request.envelope.has_guild_launch_authority() {
        return Err(CommandLedgerError::NotAdmissible);
    }
    super::bindings::require_conversation_authority(state, request.binding.as_ref())
        .map_err(|_| CommandLedgerError::Conflict)?;
    if let Some(proof) = &request.envelope.continuation {
        let parent = state
            .agent_commands
            .get(&proof.parent_command_id)
            .ok_or(CommandLedgerError::NotFound)?;
        proof.require_parent(&request.envelope, &parent.receipt)?;
    }
    let key = (request.scope(), request.key_sha256.clone());
    if let Some(id) = state.agent_command_keys.get(&key) {
        if state.queued_interrupts.contains_key(id) {
            return Err(CommandLedgerError::IdempotencyConflict);
        }
        let current = state
            .agent_commands
            .get(id)
            .ok_or(CommandLedgerError::Corrupt)?;
        return request.replay(current.clone());
    }
    if let Some(event) = request.envelope.external_event_key() {
        if state
            .agent_commands
            .values()
            .any(|record| record.receipt.envelope.external_event_key().as_ref() == Some(&event))
        {
            return Err(CommandLedgerError::IdempotencyConflict);
        }
    }
    if request.envelope.continuation.is_none() {
        if let (Some(proof), Some(event)) =
            (&request.binding, request.envelope.command.external_event())
        {
            if let Some(resets) = state.binding_resets.get(&proof.binding.binding_id) {
                resets
                    .require_input(proof, event)
                    .map_err(|_| CommandLedgerError::Conflict)?;
            }
        }
    }
    let agent = state
        .agents
        .get(&request.envelope.agent_id)
        .ok_or(CommandLedgerError::NotFound)?;
    let parent = state
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or(CommandLedgerError::NotFound)?;
    validate_command_reservation(request, agent, parent)?;
    if matches!(
        request.envelope.command,
        crate::sandbox::agent_io::AgentCommand::Message { .. }
    ) && request.envelope.continuation.is_none()
        && state.admission_control.operator_stop.is_some()
    {
        return Err(CommandLedgerError::AdmissionPaused);
    }
    if agent.bootstrap_operation(parent).is_some()
        && state
            .workspaces
            .get(&agent.workspace_id)
            .is_none_or(|workspace| agent.bootstrap_lineage(parent, workspace).is_none())
    {
        return Err(CommandLedgerError::NotAdmissible);
    }
    crate::sandbox::agent_io::validate_command_reservation_policy(
        request,
        parent,
        state.resource_policies.get(&parent.id),
    )?;
    let waiting = state
        .agent_commands
        .values()
        .filter(|command| {
            command.receipt.envelope.agent_id == agent.id
                && command.status == AgentResponseStatus::Queued
        })
        .count();
    request.require_queue_capacity(waiting as u64)?;
    if let Some((turn, expected_answer)) =
        crate::sandbox::agent_io::admission_predecessor(&request.envelope.command)?
    {
        let cursor = expected_answer.map_or(turn, |a| a.answer_sequence);
        if state.agent_commands.values().any(|command| {
            command.receipt.envelope.agent_id == agent.id
                && command.receipt.event_cursor >= cursor
                && matches!(
                    command.receipt.envelope.command,
                    crate::sandbox::agent_io::AgentCommand::Message { .. }
                )
        }) {
            return Err(CommandLedgerError::NotAdmissible);
        }
        let entries = state
            .agent_logs
            .get(&agent.id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let matches_history = match expected_answer {
            Some(expected) => {
                crate::sandbox::agent_io::answer_context_for_log(agent, entries)? == Some(expected)
            }
            None => crate::sandbox::agent_reads_fold::fold_agent_log(agent, entries)
                .map_err(|_| CommandLedgerError::Corrupt)?
                .transcript
                .turns
                .last()
                .is_some_and(|latest| latest.turn_sequence == turn),
        };
        crate::sandbox::agent_io::require_idle_predecessor(agent, waiting as u64, matches_history)?;
    }
    if state
        .agent_commands
        .contains_key(&request.envelope.command_id)
        || request.response_id.as_ref().is_some_and(|id| {
            state
                .agent_commands
                .values()
                .any(|command| command.receipt.response_id.as_ref() == Some(id))
        })
    {
        return Err(CommandLedgerError::Conflict);
    }
    let order = state
        .agent_command_orders
        .get(&agent.id)
        .map_or(0, |lane| lane.last_order)
        .checked_add(1)
        .ok_or(CommandLedgerError::Corrupt)?;
    let target_turn = (!matches!(
        request.envelope.command,
        crate::sandbox::agent_io::AgentCommand::Message { .. }
    ))
    .then_some(agent.conversation.active_turn)
    .flatten();
    let record = request.record(order, agent.conversation.last_seq, target_turn)?;
    let id = record.receipt.envelope.command_id.clone();
    let origin = match purpose {
        ReservationUse::Ordinary => {
            super::transactions::revive_admission::command_origin(state, parent, &record)
        }
        ReservationUse::Startup => None,
    };
    if let Some(evidence) = &request.admission_audit {
        let audit = crate::sandbox::agent_io::CommandAuthorizationAudit::new(
            &record,
            crate::sandbox::agent_io::CommandAuthorizationEffect::Admission,
            vec![evidence.clone()],
        )?;
        super::command_audit::append(state, audit)?;
    }
    state
        .agent_command_orders
        .entry(request.envelope.agent_id.clone())
        .or_default()
        .last_order = order;
    state.agent_command_keys.insert(key, id.clone());
    if let Some(origin) = origin {
        state.lifecycle_command_origins.insert(id.clone(), origin);
    }
    state.agent_commands.insert(id, record.clone());
    Ok(CommandReservationResult::Created(Box::new(record)))
}
