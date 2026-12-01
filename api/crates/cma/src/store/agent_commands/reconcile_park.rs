//! Reconciliation disposition is metadata on the existing command, independent
//! of its public status and of command admission, claims and dispatch.
pub(crate) mod recovery;

use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{ApplyError, MongoSandboxStore};

pub(in crate::store) const FIELD: &str = "command_reconciliation_block_v1";
const STOP_RESPONSE_FAILURE_CHECKED: &str = "stop_response_failure_checked";
const RETRY_MINUTES: i32 = 1;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Reason {
    MalformedEnvelope,
    InvalidLane,
    InvalidFold,
    LaneRead,
    MissingAgent,
    MissingLane,
    UnsupportedAgent,
    UnsupportedLane,
    AgentRead,
    EvidenceRead,
    EvidenceCapacity,
    MissingEvidence,
    InvalidEvidence,
    StopResponseRuntimeReplaced,
    StopResponseTurnChanged,
    StopResponseSourceSettled,
    ContinuationRead,
    ContinuationFold,
}

impl Reason {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::MalformedEnvelope => "malformed_envelope",
            Self::InvalidLane => "invalid_lane",
            Self::InvalidFold => "invalid_fold",
            Self::LaneRead => "lane_read",
            Self::MissingAgent => "missing_agent",
            Self::MissingLane => "missing_lane",
            Self::UnsupportedAgent => "unsupported_agent",
            Self::UnsupportedLane => "unsupported_lane",
            Self::AgentRead => "agent_read",
            Self::EvidenceRead => "evidence_read",
            Self::EvidenceCapacity => "evidence_capacity",
            Self::MissingEvidence => "missing_evidence",
            Self::InvalidEvidence => "invalid_evidence",
            Self::StopResponseRuntimeReplaced => "stop_response_runtime_replaced",
            Self::StopResponseTurnChanged => "stop_response_turn_changed",
            Self::StopResponseSourceSettled => "stop_response_source_settled",
            Self::ContinuationRead => "continuation_read",
            Self::ContinuationFold => "continuation_fold",
        }
    }

    pub(crate) const fn parked(self) -> bool {
        matches!(
            self,
            Self::InvalidLane | Self::InvalidFold | Self::InvalidEvidence
        ) || self.stop_response_target_loss()
    }

    const fn stop_response_target_loss(self) -> bool {
        matches!(
            self,
            Self::StopResponseRuntimeReplaced
                | Self::StopResponseTurnChanged
                | Self::StopResponseSourceSettled
        )
    }
}

const STOP_RESPONSE_TARGET_LOSS: [&str; 3] = [
    Reason::StopResponseRuntimeReplaced.code(),
    Reason::StopResponseTurnChanged.code(),
    Reason::StopResponseSourceSettled.code(),
];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    pub(crate) id: Uuid,
    pub(crate) reason: Reason,
}

impl Block {
    fn new(reason: Reason) -> Self {
        Self {
            id: Uuid::new_v4(),
            reason,
        }
    }

    pub(super) fn identity(self) -> Document {
        doc! {format!("{FIELD}.id"):self.id.to_string()}
    }

    pub(super) fn log(self, command: &str, agent: Option<&str>) {
        tracing::warn!(
            event = "agent_command_reconciliation_blocked",
            command_sha256 = %digest(command),
            agent_sha256 = agent.map(digest).as_deref(),
            reason = self.reason.code(),
            disposition = if self.reason.parked() { "parked" } else { "deferred" },
            "Agent command reconciliation blocked"
        );
    }
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub(super) fn active() -> Document {
    doc! {"$and":[
        {"$eq":[format!("${FIELD}.version"),1_i32]},
        {"$eq":[{"$ifNull":[format!("${FIELD}.command_revision"),null]},
            {"$ifNull":["$revision",null]}]},
        {"$or":[
            {"$eq":[{"$type":format!("${FIELD}.operation_sequence")},"missing"]},
            {"$eq":[format!("${FIELD}.operation_sequence"),
                format!("${DISPATCH}.operation_sequence")]},
        ]},
        {"$or":[
            {"$eq":[format!("${FIELD}.parked"),true]},
            {"$gt":[format!("${FIELD}.retry_after"),"$$NOW"]},
        ]},
    ]}
}

pub(super) fn blocked(row: &Document) -> bool {
    row.get_document(FIELD).is_ok_and(|marker| {
        marker.get_i32("version").ok() == Some(1)
            && marker.get("command_revision") == Some(row.get("revision").unwrap_or(&Bson::Null))
            && marker.get("operation_sequence").is_none_or(|sequence| {
                dispatch(row)
                    .ok()
                    .and_then(|dispatch| dispatch.get("operation_sequence"))
                    == Some(sequence)
            })
            && (marker.get_bool("parked").ok() == Some(true)
                || marker
                    .get_datetime("retry_after")
                    .is_ok_and(|at| *at > mongodb::bson::DateTime::now()))
    })
}

pub(super) fn stop_response_needs_failure_check(row: &Document) -> bool {
    row.get_document("turn_cancel").is_ok()
        && blocked(row)
        && row.get_document(FIELD).is_ok_and(|marker| {
            marker.get_bool("parked").ok() == Some(true)
                && marker
                    .get_str("reason")
                    .is_ok_and(|reason| STOP_RESPONSE_TARGET_LOSS.contains(&reason))
                && marker.get_bool(STOP_RESPONSE_FAILURE_CHECKED).ok() != Some(true)
        })
}

pub(super) fn blocks_discovery() -> Document {
    doc! {"$and": [active(), {"$not": [{"$and": [
        {"$eq": [{"$type": "$turn_cancel"}, "object"]},
        {"$eq": [format!("${FIELD}.parked"), true]},
        {"$in": [format!("${FIELD}.reason"), STOP_RESPONSE_TARGET_LOSS]},
        {"$ne": [{"$ifNull": [format!("${FIELD}.{STOP_RESPONSE_FAILURE_CHECKED}"), false]}, true]},
    ]}]}]}
}

pub(super) async fn confirm_stop_response_failure_checked(
    store: &MongoSandboxStore,
    row: &Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let updated = store
        .agent_commands
        .update_one(
            exact(row)?,
            doc! {"$set": {format!("{FIELD}.{STOP_RESPONSE_FAILURE_CHECKED}"): true}},
        )
        .session(session)
        .await?;
    if updated.modified_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

pub(super) fn requires_review(row: &Document) -> bool {
    row.get_document(FIELD).is_ok_and(|marker| {
        marker.get_bool("parked").ok() == Some(true)
            && marker.get_str("reason").ok() == Some(Reason::InvalidEvidence.code())
    }) && blocked(row)
}

fn marker(
    block: Block,
    row: &Document,
    agent: Option<&Document>,
    operation_sequence: Option<&Bson>,
) -> Document {
    let command = row.get_str("_id").unwrap_or_default();
    let agent_id = agent.and_then(|agent| agent.get_str("_id").ok());
    let mut marker = doc! {
        "version":1_i32,
        "id":block.id.to_string(),
        "reason":block.reason.code(),
        "parked":block.reason.parked(),
        "command_revision":row.get("revision").cloned().unwrap_or(Bson::Null),
        "command_sha256":digest(command),
        "agent_sha256":agent_id.map(digest),
        "source":option_env!("CHRONO_BUILD_SHA").unwrap_or("development"),
    };
    if let Some(sequence) = operation_sequence {
        marker.insert("operation_sequence", sequence.clone());
    }
    if block.reason.stop_response_target_loss() {
        marker.insert(STOP_RESPONSE_FAILURE_CHECKED, true);
    }
    marker
}

fn update(block: Block, marker: Document) -> Vec<Document> {
    let retry_after = if block.reason.parked() {
        Bson::Null
    } else {
        doc! {"$dateAdd":{"startDate":"$$NOW","unit":"minute","amount":RETRY_MINUTES}}.into()
    };
    vec![doc! {"$set":{FIELD:{"$mergeObjects":[
        {"$literal":marker},
        {"first_at":{"$ifNull":[format!("${FIELD}.first_at"),"$$NOW"]},
            "last_at":"$$NOW","retry_after":retry_after},
    ]}}}]
}

fn exact(row: &Document) -> Result<Document, CommandLedgerError> {
    Ok(
        doc! {"_id":row.get("_id").ok_or(CommandLedgerError::Corrupt)?,
        "$expr":{"$eq":["$$ROOT",{"$literal":row}]}},
    )
}

const DISPATCH: &str = "record.work.dispatch";

fn dispatch(row: &Document) -> Result<&Document, CommandLedgerError> {
    row.get_document("record")
        .and_then(|record| record.get_document("work"))
        .and_then(|work| work.get_document("dispatch"))
        .map_err(|_| CommandLedgerError::Corrupt)
}

fn command_filter(row: &Document) -> Result<Document, CommandLedgerError> {
    // A failed recheck may replace only the predecessor park it inspected.
    if stop_response_needs_failure_check(row) {
        return exact(row);
    }
    let dispatch = dispatch(row)?;
    Ok(doc! {
        "_id": row.get("_id").ok_or(CommandLedgerError::Corrupt)?,
        "revision": row.get_i64("revision").map_err(|_| CommandLedgerError::Corrupt)?,
        "status": row.get_str("status").map_err(|_| CommandLedgerError::Corrupt)?,
        "$expr": {"$and": [
            {"$eq": [format!("${DISPATCH}"), {"$literal": dispatch}]},
            {"$not": [active()]},
        ]},
    })
}

async fn fence_dependency(
    collection: &Collection<Document>,
    row: &Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let result = collection
        .update_one(
            exact(row)?,
            doc! {"$inc":{"command_reconciliation_fence":1_i64}},
        )
        .session(session)
        .await?;
    if result.modified_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

pub(super) async fn fence_legacy_evidence(
    store: &MongoSandboxStore,
    agent: &AgentId,
    sequence: u64,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    const FENCE: &str = "command_reconciliation_evidence_fence";
    let id = super::super::agent_log::log_id(agent, sequence);
    let row = store
        .agent_log
        .find_one(doc! {"_id": &id})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Conflict)?;
    let mut filter = exact(&row)?;
    filter.insert(FENCE, doc! {"$exists": false});
    // The read shares the fold's snapshot. A real write conflicts with a
    // replacement of this row even when the repair leaves the Agent untouched.
    let fenced = store
        .agent_log
        .update_one(filter, doc! {"$set": {FENCE: true}})
        .session(&mut *session)
        .await?;
    if fenced.modified_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    // Keep the immutable evidence bytes, including any retained digest, intact
    // when the transaction becomes visible.
    let restored = store
        .agent_log
        .update_one(doc! {"_id": &id, FENCE: true}, doc! {"$unset": {FENCE: ""}})
        .session(session)
        .await?;
    if restored.modified_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}

pub(super) async fn block(
    store: &MongoSandboxStore,
    command: &Document,
    reason: Reason,
    agent: Option<&Document>,
    lane: Option<&Document>,
    session: &mut ClientSession,
) -> Result<Block, ApplyError> {
    let block = Block::new(reason);
    // Make the dependencies part of the write set for a permanent park. A
    // concurrently repaired dependency or settled command must win the race.
    if reason.parked() {
        if let Some(agent) = agent {
            fence_dependency(&store.agents, agent, &mut *session).await?;
        }
        if let Some(lane) = lane {
            fence_dependency(&store.agent_command_orders, lane, &mut *session).await?;
        }
    }
    let result = store
        .agent_commands
        .update_one(
            command_filter(command)?,
            update(
                block,
                marker(
                    block,
                    command,
                    agent,
                    dispatch(command)?.get("operation_sequence"),
                ),
            ),
        )
        .session(session)
        .await?;
    if result.modified_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(block)
}

#[cfg(test)]
pub(in crate::store) async fn assert_stale_predecessor_park_is_fenced(
    store: &MongoSandboxStore,
    predecessor: &Document,
) {
    use crate::store::sandbox_mongo::start_transaction;

    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        block(
            store,
            predecessor,
            Reason::MissingEvidence,
            None,
            None,
            &mut session
        )
        .await,
        Err(ApplyError::Domain(CommandLedgerError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
}

#[cfg(test)]
pub(in crate::store) async fn publish_fixture_review_park(
    store: &MongoSandboxStore,
    id: &layer2_core::ids::AgentCommandId,
) {
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};

    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let row = store
        .agent_commands
        .find_one(doc! {"_id": id.as_str(), "status": "in_progress"})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert!(!requires_review(&row));
    // Commit the real marker while the fixture keeps its source log readable.
    block(
        store,
        &row,
        Reason::InvalidEvidence,
        None,
        None,
        &mut session,
    )
    .await
    .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
}

pub(super) async fn malformed(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<(), CommandLedgerError> {
    // Only the supported command schema defines the reconciliation marker.
    if super::super::sandbox_mongo::require_version(row).is_err() {
        crate::telemetry::command_reconcile::Outcome::UnsupportedEnvelope.record();
        return Ok(());
    }
    let block = Block::new(Reason::MalformedEnvelope);
    let filter = doc! {"$and": [exact(row)?, doc! {"$expr": {"$not": [active()]}}]};
    let changed = store
        .agent_commands
        .update_one(filter, update(block, marker(block, row, None, None)))
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    if changed.modified_count == 1 {
        crate::telemetry::command_reconcile::Outcome::Blocked(block).record();
        block.log(row.get_str("_id").unwrap_or_default(), None);
    }
    Ok(())
}

pub(super) async fn confirmed(
    store: &MongoSandboxStore,
    command: &str,
    block: Block,
    at: Option<mongodb::bson::Timestamp>,
) -> Result<bool, CommandLedgerError> {
    let mut filter = block.identity();
    filter.insert("_id", command);
    let mut session = store
        .client
        .start_session()
        .causal_consistency(true)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    if let Some(at) = at {
        session.advance_operation_time(at);
    }
    store
        .agent_commands
        .find_one(filter)
        .projection(doc! {"_id":1})
        .max_time(std::time::Duration::from_secs(2))
        .session(&mut session)
        .await
        .map(|found| found.is_some())
        .map_err(|_| CommandLedgerError::Unavailable)
}
