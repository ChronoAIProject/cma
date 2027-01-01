//! Fetch bounded status evidence for a page in the caller's existing snapshot.
use super::{
    activity, read_with_turn,
    rules::{evidence_needed, row_read, EvidenceSize, RowRead},
    unavailable, Observation, READ_LIMIT,
};
use crate::{
    agent_commands::records::read as read_command, agent_log_codec::read_entry,
    snapshot_hierarchy::TaskEvidence, CoreStore,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentTaskStatus};
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};
use std::collections::HashMap;

const BATCH_SIZE: usize = 100;
const EVIDENCE_BYTES: i32 = 64 * 1024;

// Avoid combining several individually valid 16 MiB records into an invalid
// Mongo result. Large evidence keeps the original sequential read contract.
// formal: blocked — Replace a large document by its size mark. | MongoDB aggregation | The server measures the stored row. | agent_task_status::a_batch_looks_up_only_what_its_caller_needs
fn bounded() -> Document {
    let large = doc! {"$gt": [{"$bsonSize": "$$ROOT"}, EVIDENCE_BYTES]};
    doc! {"large": large.clone(), "document": {"$cond": [large, Bson::Null, "$$ROOT"]}}
}

/// The stages that read the status evidence of a page, and its activity if wanted.
// formal: blocked — Look up the status evidence only for a Ready Agent when the activity is read beside it. | MongoDB aggregation | The server joins, sorts and bounds the rows. | agent_task_status::a_batch_looks_up_only_what_its_caller_needs
pub fn pipeline(agents: &[&Agent], include_activity: bool) -> Vec<Document> {
    let status_agent_id = if include_activity {
        // Foreign agent IDs are BSON strings. A non-Ready Agent must seek a
        // disjoint index range, even when its retained history is large.
        Bson::Document(doc! {"$cond": [{"$eq": ["$status", "ready"]}, "$_id", false]})
    } else {
        Bson::String("$_id".into())
    };
    let mut stages = vec![
        doc! {"$match": {"_id": {"$in": agents.iter().map(|a| a.id.as_str()).collect::<Vec<_>>()}}},
        doc! {"$project": {"_id": 1, "last_seq": 1, "status_agent_id": status_agent_id,
        "active_turn": "$record.conversation.active_turn"}},
        doc! {"$lookup": {
            "from": "agent_log", "localField": "status_agent_id", "foreignField": "agent_id", "as": "latest",
            "pipeline": [
                {"$match": {"record.kind.type": {"$in": ["created", "turn_started", "turn_completed", "turn_failed", "turn_interrupted", "conversation_gap"]}}},
                {"$sort": {"seq": -1}}, {"$limit": 1}, {"$replaceWith": bounded()},
            ],
        }},
        doc! {"$set": {"latest": {"$arrayElemAt": ["$latest", 0]}}},
        doc! {"$lookup": {
            "from": "agent_log", "localField": "status_agent_id", "foreignField": "agent_id", "as": "gap",
            "let": {"latest": "$latest.document", "head": "$last_seq"},
            "pipeline": [
                {"$match": {"record.kind.type": "conversation_gap", "$expr": {"$and": [
                    {"$eq": ["$$latest.record.kind.type", "turn_completed"]},
                    {"$lte": ["$$latest.seq", "$$head"]},
                    {"$gt": ["$seq", "$$latest.record.kind.turn_sequence"]},
                    {"$lt": ["$seq", "$$latest.seq"]},
                ]}}},
                {"$sort": {"seq": -1}}, {"$limit": 1}, {"$replaceWith": bounded()},
            ],
        }},
        doc! {"$lookup": {
            "from": "agent_commands", "localField": "status_agent_id", "foreignField": "agent_id", "as": "pending",
            "pipeline": [
                {"$match": {"status": {"$in": ["queued", "in_progress", "waiting_action"]}}},
                {"$limit": 1}, {"$replaceWith": bounded()},
            ],
        }},
        doc! {"$project": {
            "_id": 1, "last_seq": 1, "latest": 1, "active_turn": 1,
            "gap": {"$arrayElemAt": ["$gap", 0]},
            "pending": {"$arrayElemAt": ["$pending", 0]},
        }},
    ];
    // Activity uses a head-fenced gap and start. Status uses the gap between
    // the observed start and completion, and also detects a row past the head.
    if include_activity {
        stages.extend(activity::lookups());
    }
    stages
}

/// Read only the status of each Agent.
// formal: core — Read the batch without activity and keep each status. | Rust map | Drop the observed turn. | agent_task_status::rules::evidence_needed
pub async fn read_many<'a>(
    store: &CoreStore,
    agents: impl IntoIterator<Item = &'a Agent>,
    session: &mut ClientSession,
) -> Result<HashMap<AgentId, AgentTaskStatus>, SandboxStoreError> {
    Ok(read_batch(store, agents, session, false)
        .await?
        .into_iter()
        .map(|(id, evidence)| (id, evidence.observation.0))
        .collect())
}

/// Read the status of each Agent, and its last activity if wanted.
// formal: core — Query only the Agents that need log evidence, and require exactly one row for each of them. | MongoDB cursor and Rust map | The map refuses a foreign or repeated row, and a missing one stays in it. | agent_task_status::rules::evidence_needed
pub async fn read_batch<'a>(
    store: &CoreStore,
    agents: impl IntoIterator<Item = &'a Agent>,
    session: &mut ClientSession,
    include_activity: bool,
) -> Result<HashMap<AgentId, TaskEvidence>, SandboxStoreError> {
    let mut results = HashMap::new();
    let mut queried = Vec::new();
    for agent in agents {
        if evidence_needed(agent.status, include_activity) {
            queried.push(agent);
        } else {
            results.insert(
                agent.id.clone(),
                TaskEvidence {
                    observation: (AgentTaskStatus::from_latest(agent, None, None, false), None),
                    activity_at: None,
                    task_started_at: None,
                },
            );
        }
    }
    for batch in queried.chunks(BATCH_SIZE) {
        let mut cursor = store
            .agents()
            .aggregate(pipeline(batch, include_activity))
            .max_time(READ_LIMIT)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let mut remaining: HashMap<_, _> = batch
            .iter()
            .map(|agent| (agent.id.as_str(), *agent))
            .collect();
        while cursor.advance(&mut *session).await.map_err(unavailable)? {
            let row: Document = cursor.deserialize_current().map_err(unavailable)?;
            let id = row.get_str("_id").map_err(|_| corrupt())?;
            let agent = remaining.remove(id).ok_or_else(corrupt)?;
            let (activity_at, task_started_at) = if include_activity {
                activity::read(agent, &row)?
            } else {
                (None, None)
            };
            let observation = match decode(agent, &row)? {
                Some(status) => status,
                None => read_with_turn(store, agent, session).await?,
            };
            results.insert(
                agent.id.clone(),
                TaskEvidence {
                    observation,
                    activity_at,
                    task_started_at,
                },
            );
        }
        if !remaining.is_empty() {
            return Err(corrupt());
        }
    }
    Ok(results)
}

// formal: core — Decode a row whose columns all fit, and leave one with a large column to the single lookups. | BSON getters, log and command decoder | Layer 2 judges the evidence. Also decided by agent_task_status::rules::evidence_needed. | agent_task_status::rules::row_read
fn decode(agent: &Agent, row: &Document) -> Result<Option<Observation>, SandboxStoreError> {
    if !evidence_needed(agent.status, false) {
        return Ok(Some((
            AgentTaskStatus::from_latest(agent, None, None, false),
            None,
        )));
    }
    match row_read(size(row, "latest"), size(row, "gap"), size(row, "pending")) {
        RowRead::Decode => {}
        RowRead::Sequential => return Ok(None),
        RowRead::Refuse => return Err(corrupt()),
    }
    let latest = evidence(row, "latest")?.map(read_entry).transpose()?;
    let gap = evidence(row, "gap")?.map(read_entry).transpose()?;
    let pending = evidence(row, "pending")?;
    if let Some(document) = pending {
        read_command(document).map_err(|_| corrupt())?;
    }
    Ok(Some((
        AgentTaskStatus::from_latest(agent, latest.as_ref(), gap.as_ref(), pending.is_some()),
        AgentTaskStatus::observed_turn(agent, latest.as_ref()),
    )))
}

// formal: blocked — Name what a column holds from its size mark. | BSON Document | Read the mark only as a Boolean of a document. | agent_task_status::the_first_unfit_column_decides
fn size(row: &Document, field: &str) -> EvidenceSize {
    let Some(value) = row.get(field) else {
        return EvidenceSize::Absent;
    };
    match value.as_document().map(|column| column.get_bool("large")) {
        Some(Ok(false)) => EvidenceSize::Fits,
        Some(Ok(true)) => EvidenceSize::Large,
        Some(Err(_)) | None => EvidenceSize::Unreadable,
    }
}

// formal: blocked — Borrow the document of a column. | BSON Document | An absent column has none; anything but a document is refused. | agent_task_status::the_first_unfit_column_decides
fn evidence<'a>(row: &'a Document, field: &str) -> Result<Option<&'a Document>, SandboxStoreError> {
    row.get(field)
        .map(|value| {
            value
                .as_document()
                .ok_or_else(corrupt)?
                .get_document("document")
                .map_err(|_| corrupt())
        })
        .transpose()
}

// formal: blocked — Construct the fixed error of an invalid batch. | Layer 2 store error | The error has one fixed text. | agent_task_status::a_batch_needs_exactly_one_row_for_each_agent
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("task status batch evidence is invalid".into())
}
