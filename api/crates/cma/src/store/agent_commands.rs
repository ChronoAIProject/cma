//! Durable command/response reservation in an additive ledger. No runtime input
//! is issued here; unknown commits are recovered by the same idempotency key.

use cma_core_store::command_reconcile_heads as reconcile_heads;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedQueuedInterrupt, AgentCommandStore, CommandLedgerError,
    CommandReservation, CommandReservationResult, QueuedInterruptReservation,
};
use mongodb::bson::doc;

use super::sandbox_mongo::MongoSandboxStore;

pub(super) mod audit;
pub(in crate::store) mod batch_settle;
pub(super) mod binding;
pub(super) mod command_review;
mod control_resources;
mod indexes;
mod interrupting_message;
pub(in crate::store) mod lane_records;
#[cfg(test)]
mod lane_records_tests;
mod pickup;
pub(in crate::store) mod queued_cancellation;
mod queued_input;
pub(in crate::store) mod reconcile;
pub(super) mod reconcile_park;
pub(in crate::store) mod reconcile_readback;
pub(in crate::store) mod records;
pub(in crate::store) mod reserve;
mod retry;
#[cfg(test)]
mod retry_tests;
mod startup;
#[cfg(test)]
mod startup_tests;
pub(in crate::store) mod targeted_control;
pub(in crate::store) mod unclaimed;
pub(in crate::store) mod worker;
#[path = "../../../cma-core-store/src/command_worker_claim.rs"]
pub(in crate::store) mod worker_apply;

pub(super) use indexes::ensure_indexes;
pub(super) use lane_records::read as read_command_lane;
pub(in crate::store) use pickup::pending_interrupt_index;
#[cfg(test)]
pub(super) use records::document as command_document;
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

    async fn reserve_guarded_command(
        &self,
        request: CommandReservation,
        guard: reserve::ReservationGuard<'_>,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_command");
        let result = async {
            request.require_non_channel()?;
            request.validate()?;
            request.require_current_authority()?;
            // Local period-row writers are scheduled for the whole retry loop
            // (concurrency rule 5); the guard drops with this block, before
            // the admission telemetry below is recorded.
            let _platform = match request.envelope.command {
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. } => {
                    self.platform_write_guard().await
                }
                _ => None,
            };
            retry::reserve_command(self, &request, guard).await
        }
        .await;
        observation.reservation(&result);
        if matches!(&result, Ok(CommandReservationResult::Created(_))) {
            self.notify_agent_command_admitted_for_sandbox(&request.parent.sandbox_id);
        }
        result
    }

    pub(super) fn notify_agent_command_admitted(&self) {
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
    }

    pub(in crate::store) fn notify_agent_command_admitted_for_sandbox(
        &self,
        sandbox_id: &layer2_core::SandboxId,
    ) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.command_committed(sandbox_id);
        } else {
            self.notify_agent_command_admitted();
        }
    }

    pub(in crate::store) fn notify_revived_agents(
        &self,
        sandbox_id: &layer2_core::SandboxId,
        ready_agents: Vec<layer2_core::AgentId>,
    ) {
        for agent_id in ready_agents {
            let _ = self.agent_turn_terminal.send(agent_id);
        }
        self.notify_agent_command_admitted_for_sandbox(sandbox_id);
    }
}

// formal: core — Classify an owner review candidate from retained dispatch and marker evidence. | command_review_page::rules::eligible
pub(super) fn command_requires_review(
    command: &AdmittedAgentCommand,
    row: &mongodb::bson::Document,
) -> bool {
    cma_core_store::command_review_page::rules::eligible(
        command.status.is_terminal(),
        command.work.dispatch.is_some(),
        reconcile_park::requires_review(row),
    )
}

fn response_lookup_failure(error: mongodb::error::Error) -> CommandLedgerError {
    use mongodb::error::ErrorKind;
    let reason = match error.kind.as_ref() {
        ErrorKind::Command(_) => "command",
        ErrorKind::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => "io_timeout",
        ErrorKind::Io(_) => "io",
        ErrorKind::ServerSelection { .. } => "server_selection",
        ErrorKind::ConnectionPoolCleared { .. } => "connection_pool_cleared",
        ErrorKind::InvalidResponse { .. } => "invalid_response",
        _ => "driver",
    };
    tracing::warn!(
        reason,
        driver_code = crate::store::driver_code(&error),
        "Response command lookup failed"
    );
    CommandLedgerError::Unavailable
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
        let sandbox_id = request.message.parent.sandbox_id.clone();
        let result = interrupting_message::run(self, request).await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.message.status.is_terminal())
        {
            self.notify_agent_command_admitted_for_sandbox(&sandbox_id);
        }
        observation.result(&result);
        result
    }

    fn supports_queued_interrupt(&self) -> bool {
        true
    }

    async fn reserve_queued_interrupt(
        &self,
        request: QueuedInterruptReservation,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        let mut observation = crate::telemetry::work::Admission::new("reserve_queued_interrupt");
        let sandbox_id = request.pair.message.parent.sandbox_id.clone();
        let result = interrupting_message::queued(self, request).await;
        if result
            .as_ref()
            .is_ok_and(|accepted| !accepted.pair.message.status.is_terminal())
        {
            self.notify_agent_command_admitted_for_sandbox(&sandbox_id);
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
        let mut cursor = self
            .agent_commands
            .find(doc! { "agent_id": agent_id.as_str(), "status": records::claimable_status_filter() })
            .sort(doc! { "agent_order": 1 })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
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
        let sandbox_id = request.command.parent.sandbox_id.clone();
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
            self.notify_agent_command_admitted_for_sandbox(&sandbox_id);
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
        let row = self
            .agent_commands
            .find_one(doc! { "scope": scope, "key_sha256": key_sha256 })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        targeted_control::read_optional_command(self, row).await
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
        let row = self
            .agent_commands
            .find_one(doc! { "external_event_key": key })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        targeted_control::read_optional_command(self, row).await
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
        targeted_control::read_optional_command(self, first).await
    }

    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .agent_commands
            .find_one(doc! { "response_id": id.as_str() })
            .await
            .map_err(response_lookup_failure)?;
        targeted_control::read_optional_command(self, row).await
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::Exact)
            .await
    }

    async fn reserve_guild_launch(
        &self,
        request: CommandReservation,
        admission: &layer2_core::guild_shares::launch::GuildLaunchAdmission,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::GuildLaunch(admission))
            .await
    }

    async fn reserve_retained_append(
        &self,
        request: CommandReservation,
        observed: &layer2_core::sandbox::Agent,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::RetainedAppend(observed))
            .await
    }

    async fn reserve_command_at_sandbox_fence(
        &self,
        request: CommandReservation,
        expected_fence: u64,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve_guarded_command(request, reserve::ReservationGuard::Sandbox(expected_fence))
            .await
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .agent_commands
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        targeted_control::read_optional_command(self, row).await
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
        let Some(row) = row else { return Ok(None) };
        let command = targeted_control::read_checked_command(self, &row).await?;
        let needs_review = command_requires_review(&command, &row);
        Ok(Some((command, needs_review)))
    }

    fn receipt_snapshot<'a>(
        &'a self,
        agent: &'a layer2_core::AgentId,
        id: &'a AgentCommandId,
    ) -> Option<layer2_core::sandbox::agent_io::ReceiptSnapshotRead<'a>> {
        Some(Box::pin(async move {
            let (snapshot, row) = super::resource_access::read_for_receipt(self, agent, id).await?;
            let command = async {
                let row = row.ok_or(CommandLedgerError::NotFound)?;
                let record = targeted_control::read_checked_command(self, &row).await?;
                Ok(layer2_core::sandbox::agent_observation::ObservedCommand {
                    review_required: command_requires_review(&record, &row),
                    record,
                })
            }
            .await;
            Ok((snapshot, command))
        }))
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

    fn supports_folded_outer_claim(&self) -> bool {
        true
    }

    async fn reserve_direct_personal_command(
        &self,
        request: layer2_core::sandbox::agent_io::DirectPersonalCommandRequest,
    ) -> Result<layer2_core::sandbox::agent_io::DirectPersonalCommandOutcome, CommandLedgerError>
    {
        reserve::direct::run(self, request).await
    }
}

#[cfg(test)]
mod mongo_contracts {
    use super::{lane_records_tests, retry_tests, startup_tests};
    use layer2_core::sandbox::{Agent, AgentStatus, AgentStopReason};
    use mongodb::bson::{doc, Document};

    pub(super) fn stop_agent_mutation(agent: &Agent, at: &str) -> Document {
        let mut stopped = agent.clone();
        stopped
            .transition(
                AgentStatus::Stopped,
                at.into(),
                Some(AgentStopReason::Owner),
            )
            .unwrap();
        let fields = super::super::agents::agent_replacement_fields(&stopped).unwrap();
        doc! {"$set": fields}
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c4_turn_replay_owns_one_debit() {
        retry_tests::exercise_replay_race().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn captured_sandbox_fence_guards_only_fresh_admission() {
        retry_tests::exercise_sandbox_fenced_admission().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn captured_sandbox_fence_accepts_settled_parent_counters() {
        super::reserve::fences::exercise_retained_sandbox_fences().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c4_paused_turns_share_revive_and_settle_on_timeout() {
        retry_tests::exercise_revive_release(true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn revive_release_matches_the_original_operation() {
        retry_tests::exercise_revive_release(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn cancelled_pause_releases_only_its_parked_messages() {
        retry_tests::exercise_cancelled_pause_release().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn successor_startup_cannot_release_a_predecessor_prompt() {
        startup_tests::exercise_startup_release().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn settle_unfinished_covers_historical_and_canonical_states() {
        lane_records_tests::exercise_destructive_settlement().await;
    }
}
