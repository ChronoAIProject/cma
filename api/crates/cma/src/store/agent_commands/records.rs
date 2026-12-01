use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck, GuardedWriteError};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandLedgerError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::options::IndexOptions;
use mongodb::{ClientSession, Collection, IndexModel};

use super::super::sandbox_mongo::{
    read_record, record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::{lane_records, ApplyError};

pub(super) const ADMITTED: &str = "admitted";
pub(super) const PENDING_STARTUP: &str = "pending_startup";
const INTERRUPTED: &str = "interrupted";
const RUNNING: &str = "running";
const LEGACY_RUNNING: &str = "in_progress";
const WAITING_ACTION: &str = "waiting_action";
pub(super) const UNFINISHED: [&str; 6] = [
    ADMITTED,
    PENDING_STARTUP,
    "queued",
    RUNNING,
    LEGACY_RUNNING,
    WAITING_ACTION,
];

pub(super) fn dispatched_status_filter() -> Document {
    doc! { "$in": [RUNNING, LEGACY_RUNNING, WAITING_ACTION] }
}

pub(super) fn claimable_status_filter() -> Document {
    // Legacy waiting rows still require the command-level eligibility check.
    doc! { "$in": ["queued", WAITING_ACTION] }
}

pub(super) fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
    }
}

pub(in crate::store) fn document(
    record: &AdmittedAgentCommand,
) -> Result<Document, CommandLedgerError> {
    record.validate()?;
    let envelope = &record.receipt.envelope;
    let mut compatible = record.clone();
    let budget_failure = compatible.work.failure.as_mut().and_then(|failure| {
        failure.code.budget_error().inspect(|_| {
            failure.code = failure.code.legacy_code();
        })
    });
    let capacity_failure = compatible.work.failure.as_mut().is_some_and(|failure| {
        if failure.code
            == layer2_core::sandbox::agent_io::CommandFailureCode::SessionCapacityUnavailable
        {
            failure.code = failure.code.legacy_code();
            true
        } else {
            false
        }
    });
    let mut document = doc! {
        "_id": envelope.command_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "agent_id": envelope.agent_id.as_str(),
        "scope": record.scope(),
        "key_sha256": &record.key_sha256,
        "agent_order": signed(record.receipt.agent_order, "command order").map_err(|_| CommandLedgerError::Corrupt)?,
        "response_id": record.receipt.response_id.as_ref().map(|id| id.as_str()),
        "status": record_bson(&record.status).map_err(|_| CommandLedgerError::Corrupt)?,
        "queue_deadline": &record.queue_deadline,
        "revision": signed(record.revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?,
        "record": record_bson(&compatible).map_err(|_| CommandLedgerError::Corrupt)?,
    };
    if let Some(reason) = budget_failure {
        document.insert(
            "model_budget_failure",
            record_bson(&reason).map_err(|_| CommandLedgerError::Corrupt)?,
        );
    }
    if capacity_failure {
        document.insert("admission_capacity_failure", "session_capacity_unavailable");
    }
    if let Some(input) = &record.queued_input {
        document.insert(
            "queued_input",
            record_bson(input).map_err(|_| CommandLedgerError::Corrupt)?,
        );
    }
    if let Some(key) = envelope.external_event_key() {
        document.insert("external_event_key", key);
    }
    // Older binaries reject this strict-record marker before claiming the
    // command. Ignoring the additive sidecar must never dispatch original text.
    if guarded_input(record) {
        document
            .get_document_mut("record")
            .map_err(|_| CommandLedgerError::Corrupt)?
            .insert("queued_input_required", 1_i32);
    }
    Ok(document)
}

pub(in crate::store) fn read(value: &Document) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let mut retained = value.clone();
    let nested = retained
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let status = value
        .get_str("status")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if nested.get_str("status").ok() != Some(status) {
        return Err(CommandLedgerError::Corrupt);
    }
    let projected = match status {
        ADMITTED | PENDING_STARTUP => "queued",
        RUNNING => LEGACY_RUNNING,
        INTERRUPTED => "cancelled",
        other => other,
    };
    nested.insert("status", projected);
    let marker = nested.remove("queued_input_required");
    let mut record: AdmittedAgentCommand =
        read_record(&retained).map_err(|_| CommandLedgerError::Corrupt)?;
    if status == INTERRUPTED {
        let interruption = value
            .get_document("interruption")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if interruption
            .get_i64("op_fence")
            .ok()
            .is_none_or(|fence| fence < 1)
            || interruption
                .get_i64("event_cursor")
                .ok()
                .and_then(|cursor| u64::try_from(cursor).ok())
                .is_none_or(|cursor| cursor < record.receipt.event_cursor)
            || interruption
                .get_str("at")
                .ok()
                .and_then(layer2_core::seconds_from_rfc3339)
                .is_none()
            || record.work.failure.is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
    }
    record.queued_input = value
        .get("queued_input")
        .map(|input| {
            mongodb::bson::deserialize_from_bson(input.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()?;
    if marker != guarded_input(&record).then_some(mongodb::bson::Bson::Int32(1)) {
        return Err(CommandLedgerError::Corrupt);
    }
    if let Some(value) = value.get("model_budget_failure") {
        use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
        let reason: layer2_core::budget::BudgetError =
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)?;
        let failure = record
            .work
            .failure
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?;
        if record.status != AgentResponseStatus::Failed
            || record.work.dispatch.is_some()
            || failure.code != CommandFailureCode::ExecutionFailed
        {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::from_budget(reason);
    }
    if let Some(value) = value.get("admission_capacity_failure") {
        use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
        let failure = record
            .work
            .failure
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?;
        if value.as_str() != Some("session_capacity_unavailable")
            || record.status != AgentResponseStatus::Failed
            || record.work.dispatch.is_some()
            || failure.code != CommandFailureCode::ExecutionFailed
        {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::SessionCapacityUnavailable;
    }
    let expected = document(&record)?;
    if value.get("external_event_key") != expected.get("external_event_key")
        || expected.iter().any(|(key, field)| match key.as_str() {
            "record" => false,
            "status" => field.as_str() != Some(projected),
            _ => value.get(key) != Some(field),
        })
    {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(record)
}

fn guarded_input(record: &AdmittedAgentCommand) -> bool {
    record.queued_input.is_some() && !record.status.is_terminal() && record.work.dispatch.is_none()
}

pub(super) fn set_status(document: &mut Document, status: &str) -> Result<(), CommandLedgerError> {
    document.insert("status", status);
    document
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?
        .insert("status", status);
    Ok(())
}

/// The caller captures the Agent before preemption, then writes its new
/// lifecycle fence and terminal turn evidence in the same transaction.
pub struct CommandSettlementTarget<'a> {
    pub previous_agent: &'a Agent,
    pub op_id: &'a str,
    pub op_fence: u64,
}

pub struct CommandCutoff<'a> {
    pub event_cursor: u64,
    pub at: &'a str,
}

pub struct Interrupted;

impl MongoSandboxStore {
    /// Settle this Agent's outstanding commands in the caller's transaction.
    /// The caller owns the lifecycle and output writes and commits the session.
    #[allow(dead_code, reason = "Published before the C2, C5, and C5b call sites")]
    pub async fn settle_unfinished(
        &self,
        tx: &mut ClientSession,
        target: CommandSettlementTarget<'_>,
        cutoff: CommandCutoff<'_>,
        _: Interrupted,
    ) -> Result<u64, ApplyError> {
        let agent = target.previous_agent;
        if layer2_core::seconds_from_rfc3339(cutoff.at).is_none()
            || cutoff.event_cursor < agent.conversation.last_seq
            || (agent.conversation.active_turn.is_some()
                && cutoff.event_cursor == agent.conversation.last_seq)
        {
            return Err(CommandLedgerError::Invalid.into());
        }
        let fence = check_fence(&self.agents, tx, agent.id.as_str(), target.op_fence)
            .await
            .map_err(guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let current_row = self
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        lane_records::require_destructive_settlement(&current_row, target.op_id)?;
        let current = super::super::agents::read_agent(&current_row)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if current.owner != agent.owner
            || current.sandbox_id != agent.sandbox_id
            || current.created_at != agent.created_at
            || current.conversation.last_seq != cutoff.event_cursor
            || current.conversation.active_turn.is_some()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_interrupted_turn_budget(self, agent, tx).await?;
        let mut rows = self
            .agent_commands
            .find(doc! { "agent_id": agent.id.as_str(), "status": { "$in": UNFINISHED } })
            .sort(doc! { "agent_order": 1 })
            .session(&mut *tx)
            .await?;
        let mut commands = Vec::new();
        while let Some(row) = rows.next(&mut *tx).await {
            let row = row?;
            let command = read(&row)?;
            if command.receipt.event_cursor > cutoff.event_cursor
                || command
                    .work
                    .dispatch
                    .as_ref()
                    .is_some_and(|dispatch| dispatch.operation_sequence > cutoff.event_cursor)
            {
                return Err(CommandLedgerError::Conflict.into());
            }
            commands.push(command);
        }
        if !commands.is_empty() {
            let lane = self
                .agent_command_orders
                .find_one(doc! { "_id": agent.id.as_str() })
                .session(&mut *tx)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            let mut lane = lane_records::read(&lane, agent.id.as_str())?;
            let evidence = doc! {
                "op_id": target.op_id,
                "op_fence": signed(target.op_fence, "settlement fence").map_err(|_| CommandLedgerError::Invalid)?,
                "event_cursor": signed(cutoff.event_cursor, "output cutoff").map_err(|_| CommandLedgerError::Invalid)?,
                "turn_sequence": agent.conversation.active_turn
                    .map(|sequence| signed(sequence, "interrupted turn"))
                    .transpose()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                "runtime_generation": agent.conversation.runtime_generation
                    .map(|generation| signed(generation, "interrupted runtime generation"))
                    .transpose()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                "at": cutoff.at,
            };
            for command in &mut commands {
                if command.receipt.agent_order > lane.last_order {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                if lane.lease.as_ref().is_some_and(|lease| {
                    lease.claim.command_id == command.receipt.envelope.command_id
                }) {
                    lane.lease = None;
                }
                interrupt(self, command, &evidence, tx).await?;
            }
            let result = self
                .agent_command_orders
                .update_one(
                    doc! { "_id": agent.id.as_str() },
                    doc! { "$set": lane_records::fields(&lane)? },
                )
                .session(&mut *tx)
                .await?;
            if result.matched_count != 1 {
                return Err(CommandLedgerError::Conflict.into());
            }
        }
        // A dispatched model reservation follows the turn, including turns
        // created before the common command ledger was introduced.
        super::super::budget::settle_owner_stop(self, agent, cutoff.at, tx).await?;
        tracing::debug!(
            agent_id = %agent.id.as_str(),
            op_fence = target.op_fence,
            event_cursor = cutoff.event_cursor,
            commands = commands.len(),
            "Staged unfinished command settlement"
        );
        Ok(commands.len() as u64)
    }
}

pub(super) async fn require_interrupted_turn_budget(
    store: &MongoSandboxStore,
    agent: &Agent,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    let Some(turn) = agent.conversation.active_turn else {
        return Ok(());
    };
    let Some(row) = crate::store::stale_turns::find_with_proof_budget(
        &store.model_budget,
        doc! {"_id": super::super::budget::turn_key(agent, turn)},
        tx,
        false,
    )
    .await?
    else {
        return Ok(());
    };
    #[derive(serde::Deserialize)]
    struct TurnBudgetLineage {
        owner: layer2_core::SubjectId,
        agent_id: layer2_core::AgentId,
        turn_sequence: Option<u64>,
        runtime_generation: Option<u64>,
    }
    let lineage: TurnBudgetLineage = read_record(&row).map_err(|_| CommandLedgerError::Corrupt)?;
    if lineage.owner != agent.owner
        || lineage.agent_id != agent.id
        || lineage.turn_sequence != Some(turn)
        || lineage.runtime_generation != agent.conversation.runtime_generation
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(())
}

pub(super) async fn interrupt(
    store: &MongoSandboxStore,
    command: &mut AdmittedAgentCommand,
    evidence: &Document,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    let revision =
        signed(command.revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?;
    command.revision = command
        .revision
        .checked_add(1)
        .ok_or(CommandLedgerError::Corrupt)?;
    command.status = AgentResponseStatus::Cancelled;
    command.work.lease = None;
    command.work.failure = None;
    let mut fields = document(command)?;
    fields.remove("_id");
    set_status(&mut fields, INTERRUPTED)?;
    fields.insert("interruption", evidence.clone());
    let result = store
        .agent_commands
        .update_one(
            doc! {
                "_id": command.receipt.envelope.command_id.as_str(),
                "revision": revision,
                "status": { "$in": UNFINISHED },
                "channel_history_seal": { "$exists": false },
            },
            doc! { "$set": fields, "$unset": { "model_budget_failure": "", "admission_capacity_failure": "" } },
        )
        .session(&mut *tx)
        .await?;
    if result.matched_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    super::super::budget::release_unexecuted(store, command, tx).await?;
    Ok(())
}

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    let definitions = [
        (
            "agent_command_observations",
            doc! { "status": 1, "record.receipt.admitted_at": 1, "queue_deadline": 1 },
            false,
        ),
        (
            "agent_command_answer_admission",
            doc! { "agent_id": 1, "record.receipt.envelope.command.type": 1, "record.receipt.event_cursor": 1 },
            false,
        ),
        (
            "agent_command_work_scan",
            doc! { "status": 1, "_id": 1 },
            false,
        ),
        (
            "agent_command_idempotency",
            doc! { "scope": 1, "key_sha256": 1 },
            true,
        ),
        (
            "agent_command_order",
            doc! { "agent_id": 1, "agent_order": 1 },
            true,
        ),
        (
            "agent_command_queue",
            doc! { "agent_id": 1, "status": 1, "agent_order": 1 },
            false,
        ),
        (
            "agent_command_retained_authority",
            doc! { "record.receipt.envelope.agent_id": 1, "record.status": 1 },
            false,
        ),
    ];
    let mut indexes: Vec<_> = definitions
        .into_iter()
        .map(|(name, keys, unique)| {
            IndexModel::builder()
                .keys(keys)
                .options(
                    IndexOptions::builder()
                        .name(name.to_string())
                        .unique(unique)
                        .build(),
                )
                .build()
        })
        .collect();
    indexes.push(
        IndexModel::builder()
            .keys(doc! { "response_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_command_response".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "response_id": { "$type": "string" } })
                    .build(),
            )
            .build(),
    );
    indexes.push(
        IndexModel::builder()
            .keys(doc! { "external_event_key": 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_command_external_event".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "external_event_key": { "$type": "string" } })
                    .build(),
            )
            .build(),
    );
    indexes.push(super::command_review::startup_index());
    collection
        .create_indexes(indexes)
        .await
        .map(|_| ())
        .map_err(|_| layer2_core::StoreError::Unavailable("create Agent command indexes".into()))
}
