use async_trait::async_trait;

use crate::ids::AgentCommandId;
use crate::sandbox::agent_io::{
    validate_command_reservation, AdmittedAgentCommand, AgentCommandStore, AgentResponseStatus,
    BeginFundingAdmission, CommandLedgerError, CommandReservation, CommandReservationResult,
    FundingAdmissionAttempt, FundingRefusalReason,
};
use crate::sandbox::store::InMemorySandboxStore;

#[async_trait]
impl AgentCommandStore for InMemorySandboxStore {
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

    async fn begin_funding_admission(
        &self,
        request: &CommandReservation,
    ) -> Result<BeginFundingAdmission, CommandLedgerError> {
        request.validate()?;
        let mut state = self.lock();
        let key = (request.scope(), request.key_sha256.clone());
        if let Some(id) = state.agent_command_keys.get(&key) {
            let record = state
                .agent_commands
                .get(id)
                .ok_or(CommandLedgerError::Corrupt)?;
            return Ok(BeginFundingAdmission::Existing(Box::new(record.clone())));
        }
        let key = FundingAdmissionAttempt::key(request);
        let decision = FundingAdmissionAttempt::start(
            state.funding_admission_attempts.get(&key),
            request,
            std::time::SystemTime::now(),
        )?;
        if let BeginFundingAdmission::Started(attempt) = &decision {
            state
                .funding_admission_attempts
                .insert(key, attempt.clone());
        }
        Ok(decision)
    }

    async fn refuse_funding_admission(
        &self,
        request: &CommandReservation,
        expected: &FundingAdmissionAttempt,
        reason: FundingRefusalReason,
    ) -> Result<FundingAdmissionAttempt, CommandLedgerError> {
        request.require_current_authority()?;
        let mut state = self.lock();
        if state
            .agent_command_keys
            .contains_key(&(request.scope(), request.key_sha256.clone()))
        {
            return Err(CommandLedgerError::Unavailable);
        }
        let key = FundingAdmissionAttempt::key(request);
        FundingAdmissionAttempt::require_writer(
            state.funding_admission_attempts.get(&key),
            Some(expected),
            request,
        )?;
        let refused = expected.refused(reason, std::time::SystemTime::now());
        state
            .funding_admission_attempts
            .insert(key, refused.clone());
        Ok(refused)
    }

    async fn recover_funding_admission(
        &self,
        request: &CommandReservation,
        expected: &FundingAdmissionAttempt,
    ) -> Result<(), CommandLedgerError> {
        request.require_current_authority()?;
        let mut state = self.lock();
        if state
            .agent_command_keys
            .contains_key(&(request.scope(), request.key_sha256.clone()))
        {
            return Ok(());
        }
        let key = FundingAdmissionAttempt::key(request);
        FundingAdmissionAttempt::require_writer(
            state.funding_admission_attempts.get(&key),
            Some(expected),
            request,
        )?;
        state
            .funding_admission_attempts
            .insert(key, expected.recoverable());
        Ok(())
    }

    async fn reserve_funded_command(
        &self,
        request: CommandReservation,
        expected: &FundingAdmissionAttempt,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        request.require_non_channel()?;
        request.validate()?;
        let mut state = self.lock();
        reserve_at_funding_attempt(&mut state, &request, Some(expected))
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
    reserve_at_funding_attempt(state, request, None)
}

fn reserve_at_funding_attempt(
    state: &mut super::super::State,
    request: &CommandReservation,
    attempt: Option<&FundingAdmissionAttempt>,
) -> Result<CommandReservationResult, CommandLedgerError> {
    request.require_current_authority()?;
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
        let current = state
            .agent_commands
            .get(id)
            .ok_or(CommandLedgerError::Corrupt)?;
        return request.replay(current.clone());
    }
    let funding_key = FundingAdmissionAttempt::key(request);
    FundingAdmissionAttempt::require_writer(
        state.funding_admission_attempts.get(&funding_key),
        attempt,
        request,
    )?;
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
    if waiting >= usize::from(request.queue_capacity) {
        return Err(CommandLedgerError::QueueFull);
    }
    if let Some(expected) =
        crate::sandbox::agent_io::AnswerContext::from_command(&request.envelope.command)?
    {
        if state.agent_commands.values().any(|command| {
            command.receipt.envelope.agent_id == agent.id
                && command.receipt.event_cursor >= expected.answer_sequence
                && matches!(
                    command.receipt.envelope.command,
                    crate::sandbox::agent_io::AgentCommand::Message { .. }
                )
        }) {
            return Err(CommandLedgerError::NotAdmissible);
        }
        let answer = crate::sandbox::agent_io::answer_context_for_log(
            agent,
            state
                .agent_logs
                .get(&agent.id)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        )?;
        crate::sandbox::agent_io::require_answer_context(request, agent, waiting as u64, answer)?;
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
    if let Some(attempt) = attempt {
        state
            .funding_admission_attempts
            .insert(funding_key, attempt.admitted());
    }
    state.agent_command_keys.insert(key, id.clone());
    state.agent_commands.insert(id, record.clone());
    Ok(CommandReservationResult::Created(Box::new(record)))
}
