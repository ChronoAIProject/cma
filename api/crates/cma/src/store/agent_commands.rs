//! Durable command/response reservation in an additive ledger. No runtime input
//! is issued here; unknown commits are recovered by the same idempotency key.

use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandStore, CommandLedgerError, CommandReservation,
    CommandReservationResult,
};
use mongodb::bson::doc;

use super::sandbox_mongo::MongoSandboxStore;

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
pub enum ApplyError {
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
            retry::reserve_command(self, &request).await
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

#[cfg(test)]
mod mongo_contracts {
    use super::records::{CommandCutoff, CommandSettlementTarget, Interrupted, UNFINISHED};
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, database, insert_agent, ready_agent,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{record, request};
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::SandboxStore as _;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c4_turn_replay_owns_one_debit() {
        retry::exercise_replay_race().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn settle_unfinished_covers_historical_and_canonical_states() {
        let (client, name, store) = database().await;
        let parent = active_sandbox("sbx_command_settlement");
        let agent = ready_agent(&parent, "agt_command_settlement");
        let at = agent.updated_at.as_str();
        store.create_sandbox(parent.clone()).await.unwrap();
        insert_agent(&store, &agent, at).await;
        let mut command_ids = Vec::new();
        for state in UNFINISHED {
            let mut intent = request(&agent, &parent, state);
            intent.queue_capacity = 16;
            let command = record(store.reserve_command(intent).await.unwrap());
            let id = command.receipt.envelope.command_id;
            store
                .agent_commands
                .update_one(
                    doc! { "_id":id.as_str() },
                    doc! { "$set": { "status": state, "record.status": state } },
                )
                .await
                .unwrap();
            command_ids.push(id);
        }
        let settle = |op_fence| CommandSettlementTarget {
            previous_agent: &agent,
            op_fence,
        };
        let cutoff = || CommandCutoff {
            event_cursor: agent.conversation.last_seq,
            at,
        };
        for commit in [false, true] {
            let mut tx = client.start_session().await.unwrap();
            start_transaction(&mut tx).await.unwrap();
            store
                .agents
                .update_one(
                    doc! { "_id": agent.id.as_str() },
                    doc! { "$set": { "op_lease.op_fence": 2_i64 } },
                )
                .session(&mut tx)
                .await
                .unwrap();
            assert!(matches!(
                store
                    .settle_unfinished(&mut tx, settle(1), cutoff(), Interrupted)
                    .await,
                Err(ApplyError::Domain(CommandLedgerError::StaleClaim))
            ));
            assert_eq!(
                store
                    .settle_unfinished(&mut tx, settle(2), cutoff(), Interrupted)
                    .await
                    .unwrap(),
                command_ids.len() as u64,
            );
            assert_eq!(
                store
                    .settle_unfinished(&mut tx, settle(2), cutoff(), Interrupted)
                    .await
                    .unwrap(),
                0,
            );
            if commit {
                assert!(matches!(
                    commit_transaction(&mut tx).await,
                    CommitOutcome::Committed
                ));
            } else {
                tx.abort_guarded().await.unwrap();
            }
            for id in &command_ids {
                let observed = store.get_command(id).await.unwrap().unwrap();
                assert_eq!(observed.status.is_terminal(), commit);
                assert_eq!(observed.revision, if commit { 2 } else { 1 });
            }
        }
        client.database(&name).drop().await.unwrap();
    }
}
