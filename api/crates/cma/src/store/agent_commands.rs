//! Durable command/response reservation in an additive ledger. No runtime input
//! is issued here; unknown commits are recovered by the same idempotency key.

use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandStore, CommandLedgerError, CommandReservation,
    CommandReservationResult,
};
use mongodb::bson::doc;

use super::sandbox_mongo::{
    abort_with_acknowledgment, commit_transaction, is_confirmed_body_retry, is_duplicate_key,
    start_transaction, CommitOutcome, MongoSandboxStore,
};

pub(super) mod audit;
pub(super) mod binding;
pub(super) mod command_review;
mod interrupting_message;
pub(in crate::store) mod lane_records;
pub(in crate::store) mod queued_cancellation;
mod queued_input;
pub(in crate::store) mod reconcile;
mod reconcile_heads;
pub(super) mod reconcile_park;
pub(in crate::store) mod reconcile_readback;
pub(in crate::store) mod records;
pub(in crate::store) mod reserve;
mod retry;
mod targeted_control;
pub(in crate::store) mod unclaimed;
pub(in crate::store) mod worker;
pub(in crate::store) mod worker_apply;

pub(super) use lane_records::read as read_command_lane;
#[cfg(test)]
pub(super) use records::document as command_document;
pub(super) use records::ensure_indexes;
pub(super) use records::read as read_command;

#[derive(Debug)]
pub(super) enum ApplyError {
    Domain(CommandLedgerError),
    Driver(mongodb::error::Error),
}

impl From<CommandLedgerError> for ApplyError {
    fn from(value: CommandLedgerError) -> Self {
        Self::Domain(value)
    }
}

impl From<mongodb::error::Error> for ApplyError {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

impl From<super::agent_conversation_store::ApplyError> for ApplyError {
    fn from(error: super::agent_conversation_store::ApplyError) -> Self {
        use super::agent_conversation_store::ApplyError as ConversationError;
        use layer2_core::sandbox::store::SandboxStoreError;

        match error {
            ConversationError::Driver(error) => Self::Driver(error),
            ConversationError::Domain(SandboxStoreError::Budget(reason)) => {
                CommandLedgerError::Budget(reason).into()
            }
            ConversationError::Domain(SandboxStoreError::AdmissionPaused) => {
                CommandLedgerError::AdmissionPaused.into()
            }
            ConversationError::Domain(SandboxStoreError::SessionCapacityUnavailable) => {
                CommandLedgerError::SessionCapacityUnavailable.into()
            }
            _ => CommandLedgerError::Unavailable.into(),
        }
    }
}

impl MongoSandboxStore {
    pub(super) fn notify_agent_command_admitted(&self) {
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
    }

    async fn response_identity_conflicts(
        &self,
        request: &CommandReservation,
    ) -> Result<bool, CommandLedgerError> {
        let Some(id) = request.response_id.as_ref() else {
            return Ok(false);
        };
        if self.get_response_command(id).await?.is_none() {
            return Ok(false);
        }
        // A concurrent reservation of the same key should enter the normal
        // replay path, which checks the retained authority and fingerprint.
        Ok(self
            .get_admitted_command(&request.scope(), &request.key_sha256)
            .await?
            .is_none())
    }
}

pub(super) fn command_requires_review(
    command: &AdmittedAgentCommand,
    row: &mongodb::bson::Document,
) -> bool {
    !command.status.is_terminal()
        && command.work.dispatch.is_some()
        && reconcile_park::requires_review(row)
}

#[async_trait::async_trait]
impl AgentCommandStore for MongoSandboxStore {
    async fn reserve_interrupting_message(
        &self,
        request: layer2_core::sandbox::agent_io::InterruptingMessageReservation,
    ) -> Result<layer2_core::sandbox::agent_io::AdmittedInterruptingMessage, CommandLedgerError>
    {
        let mut observation =
            crate::telemetry::work::Admission::new("reserve_interrupting_message");
        let result = interrupting_message::run(self, request).await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.message.status.is_terminal())
        {
            self.notify_agent_command_admitted();
        }
        observation.result(&result);
        result
    }

    async fn edit_queued_input(
        &self,
        request: layer2_core::sandbox::agent_io::QueuedInputReservation,
    ) -> Result<layer2_core::sandbox::agent_io::QueuedInputOutcome, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("edit_queued_input");
        let result = queued_input::run(self, request).await;
        observation.result(&result);
        result
    }
    async fn list_queued_inputs(
        &self,
        agent_id: &layer2_core::AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        use futures_util::TryStreamExt;
        let mut cursor = self.agent_commands.find(doc! { "agent_id": agent_id.as_str(), "status": { "$in": ["queued", "waiting_action"] } }).sort(doc! { "agent_order": 1 }).await.map_err(|_| CommandLedgerError::Unavailable)?;
        let mut result = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            let record = records::read(&document)?;
            if layer2_core::sandbox::agent_io::queued_cancellation_eligible(&record)
                && layer2_core::sandbox::agent_io::queued_input_editable_actor(&record)
            {
                result.push(record);
            }
            if result.len() > layer2_core::sandbox::agent_io::MAX_COMMAND_QUEUE_CAPACITY as usize {
                return Err(CommandLedgerError::Corrupt);
            }
        }
        Ok(result)
    }

    async fn cancel_queued_response(
        &self,
        request: layer2_core::sandbox::agent_io::QueuedCancellationReservation,
    ) -> Result<layer2_core::sandbox::agent_io::QueuedCancellationOutcome, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("cancel_queued_response");
        let result = queued_cancellation::run(self, request).await;
        observation.result(&result);
        result
    }

    async fn reserve_targeted_control(
        &self,
        request: layer2_core::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<layer2_core::sandbox::agent_io::AdmittedTargetedControl, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_targeted_control");
        let result = async {
            targeted_control::run(self, request, true)
                .await?
                .ok_or(CommandLedgerError::Corrupt)
        }
        .await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.record.status.is_terminal())
        {
            self.notify_agent_command_admitted();
        }
        observation.result(&result);
        result
    }

    async fn lookup_targeted_control(
        &self,
        request: layer2_core::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<Option<layer2_core::sandbox::agent_io::AdmittedTargetedControl>, CommandLedgerError>
    {
        targeted_control::run(self, request, false).await
    }

    async fn inspect_targeted_control(
        &self,
        request: layer2_core::sandbox::agent_io::TargetedControlReservation,
    ) -> Result<layer2_core::sandbox::agent_io::TargetedControlInspection, CommandLedgerError> {
        targeted_control::inspect(self, request).await
    }

    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.agent_commands
            .find_one(doc! { "scope": scope, "key_sha256": key_sha256 })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .as_ref()
            .map(records::read)
            .transpose()
    }

    async fn read_control_receipt(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<layer2_core::sandbox::agent_io::AdmittedTargetedControl>, CommandLedgerError>
    {
        targeted_control::read_receipt(self, scope, key_sha256).await
    }

    async fn get_external_event_command(
        &self,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.agent_commands
            .find_one(doc! { "external_event_key": key })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .as_ref()
            .map(records::read)
            .transpose()
    }

    async fn get_operation_command(
        &self,
        agent_id: &layer2_core::AgentId,
        operation_sequence: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        use futures_util::TryStreamExt;
        let sequence =
            i64::try_from(operation_sequence).map_err(|_| CommandLedgerError::Invalid)?;
        let mut cursor = self
            .agent_commands
            .find(doc! {
                "agent_id": agent_id.as_str(), "record.work.dispatch.operation_sequence": sequence,
            })
            .limit(2)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let first = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        if cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        first.as_ref().map(records::read).transpose()
    }

    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.agent_commands
            .find_one(doc! { "response_id": id.as_str() })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .as_ref()
            .map(records::read)
            .transpose()
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_command");
        let result = async {
            request.require_non_channel()?;
            request.validate()?;
            if self
                .fleet_log_activation
                .selected(&request.envelope.agent_id)
                && matches!(
                    request.envelope.command,
                    layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
                )
            {
                request.require_current_authority()?;
                self.prepare_fleet_log(&request.envelope.agent_id).await;
            }
            // Local period-row writers are scheduled for the whole retry loop
            // (concurrency rule 5); the guard drops with this block, before
            // the admission telemetry below is recorded.
            let _platform = match request.envelope.command {
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. } => {
                    self.platform_write_guard().await
                }
                _ => None,
            };
            let mut retries = retry::CommandAdmissionRetries::new(request.authority_deadline);
            let mut transient_abort = false;
            while retries.next().await {
                request.require_current_authority()?;
                let mut session = self
                    .client
                    .start_session()
                    .await
                    .map_err(|_| CommandLedgerError::Unavailable)?;
                start_transaction(&mut session)
                    .await
                    .map_err(|_| CommandLedgerError::Unavailable)?;
                let result = match reserve::apply(self, &request, &mut session).await {
                    Ok(result) => result,
                    Err(ApplyError::Domain(error)) => {
                        if error == CommandLedgerError::Conflict
                            && request.binding.is_none()
                            && request.envelope.continuation.is_none()
                        {
                            abort_with_acknowledgment(&mut session)
                                .await
                                .map_err(|_| CommandLedgerError::Unavailable)?;
                            tracing::info!(agent_hash = %request.admission_agent_hash(),
                                transaction_disposition = "precommit_abort_acknowledged",
                                "Command admission transaction refused");
                            return Err(CommandLedgerError::KnownAborted);
                        }
                        let _ = session.abort_guarded().await;
                        return Err(error);
                    }
                    Err(ApplyError::Driver(error)) => {
                        let _ = session.abort_guarded().await;
                        if is_confirmed_body_retry(&error) {
                            if is_duplicate_key(&error)
                                && self.response_identity_conflicts(&request).await?
                            {
                                tracing::info!(agent_hash = %request.admission_agent_hash(),
                                    condition = "response_id_exists",
                                    "Command admission identity refused");
                                return Err(CommandLedgerError::Conflict);
                            }
                            transient_abort = true;
                            tracing::info!(agent_hash = %request.admission_agent_hash(),
                                driver_code = super::member_write_diagnostics::driver_code(&error),
                                transaction_disposition = "body_retry",
                                "Command admission transaction refused");
                            continue;
                        }
                        return Err(CommandLedgerError::Unavailable);
                    }
                };
                if let Err(error) = request.require_current_authority() {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(result),
                    CommitOutcome::Retry(error) => {
                        transient_abort = true;
                        tracing::info!(agent_hash = %request.admission_agent_hash(),
                            driver_code = super::member_write_diagnostics::driver_code(&error),
                            transaction_disposition = "commit_retry",
                            "Command admission transaction refused");
                        continue;
                    }
                    // Nothing has executed. Never acknowledge an unconfirmed
                    // reservation or discard its permanent idempotency identity.
                    outcome @ (CommitOutcome::Unknown(_) | CommitOutcome::Failed(_)) => {
                        tracing::info!(agent_hash = %request.admission_agent_hash(),
                            transaction_disposition = if matches!(outcome, CommitOutcome::Unknown(_)) {
                                "commit_unknown"
                            } else {
                                "commit_failed"
                            },
                            "Command admission transaction refused");
                        return Err(CommandLedgerError::Unavailable);
                    }
                }
            }
            Err(if transient_abort
                && request.binding.is_none()
                && request.envelope.continuation.is_none()
                && matches!(request.envelope.command, layer2_core::sandbox::agent_io::AgentCommand::Message { .. })
            {
                CommandLedgerError::Unavailable
            } else {
                CommandLedgerError::Conflict
            })
        }
        .await;
        observation.reservation(&result);
        if matches!(&result, Ok(CommandReservationResult::Created(_))) {
            self.notify_agent_command_admitted();
        }
        result
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.agent_commands
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .as_ref()
            .map(records::read)
            .transpose()
    }

    async fn get_command_for_read(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<(AdmittedAgentCommand, bool)>, CommandLedgerError> {
        let row = self
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        row.as_ref()
            .map(|row| {
                let command = records::read(row)?;
                let needs_review = command_requires_review(&command, row);
                Ok((command, needs_review))
            })
            .transpose()
    }

    async fn command_review_page(
        &self,
        agent: &layer2_core::AgentId,
        owner: &layer2_core::SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<layer2_core::sandbox::store::Page<AdmittedAgentCommand>, CommandLedgerError> {
        command_review::page(self, agent, owner, after, limit).await
    }

    async fn response_source_matches(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<bool, CommandLedgerError> {
        let Some(binding) =
            layer2_core::sandbox::agent_io::CommandOutputBinding::from_record(command)
        else {
            return Ok(true);
        };
        let (fence, turn) = super::agent_log_store::command_points(self, &binding)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        Ok(binding.verify(fence.as_ref(), turn.as_ref()).is_ok())
    }
}
