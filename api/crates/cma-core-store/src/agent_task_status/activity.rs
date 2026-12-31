//! Read when the task of an Agent was last active from three small log lookups.
use crate::{
    agent_log_codec::{key::header_matches, read_entry},
    sandbox_storage::records::{read_record, signed},
};
use layer2_core::sandbox::{
    store::SandboxStoreError,
    task_activity::{TaskActivityEvidence, TASK_ACTIVITY_TYPES},
    Agent, AgentLogKind,
};
use mongodb::bson::{doc, Bson, Document};

pub mod rules;
use rules::{
    active_start_matches, activity_evidence, activity_row_current, evidence_row, EvidenceRow,
};

const ACTIVITY_EVIDENCE_BYTES: i32 = 4096;

// formal: blocked — Name the projected header fields of one log row. | MongoDB aggregation | The server returns only these fields. | agent_task_activity::the_lookups_return_one_small_row_each
fn projection() -> Document {
    doc! {"_id": 1, "document_schema_version": 1, "agent_id": 1, "seq": 1,
    "record.agent_id": 1, "record.seq": 1, "record.appended_at": 1,
    "record.kind.type": 1, "record.kind.turn_sequence": 1}
}

// formal: blocked — Build the lookup of the latest row of some kinds within the stored head. | MongoDB aggregation | The server selects, sorts and bounds the rows. | agent_task_activity::the_lookups_return_one_small_row_each
fn lookup(types: &[&str], name: &str, projection: Document) -> Document {
    doc! {"$lookup": {
        "from": "agent_log", "localField": "_id", "foreignField": "agent_id", "as": name,
        "let": {"head": "$last_seq", "active_turn": "$active_turn"},
        "pipeline": [
            {"$match": {"record.kind.type": {"$in": types}, "$expr": {"$lte": ["$seq", "$$head"]}}},
            {"$sort": {"seq": -1}}, {"$limit": 1}, {"$project": projection},
            // Even malformed timestamp/identity fields cannot inflate a batch response.
            {"$replaceWith": {"$cond": [{"$lte": [{"$bsonSize": "$$ROOT"}, ACTIVITY_EVIDENCE_BYTES]}, "$$ROOT", {"invalid": true}]}},
        ],
    }}
}

// formal: blocked — Build the three lookups for activity, gap and turn start. | MongoDB aggregation | The server adds the full start only when it is small and belongs to the active turn. | agent_task_activity::the_lookups_return_one_small_row_each
pub fn lookups() -> [Document; 3] {
    let mut start = projection();
    // Leave room for the projected header and BSON field overhead within the same cap.
    start.insert(
        "full_start",
        doc! {"$cond": [{"$and": [
            {"$ne": ["$$active_turn", Bson::Null]},
            {"$eq": ["$record.kind.turn_sequence", "$$active_turn"]},
            {"$lte": [{"$bsonSize": "$$ROOT"}, (ACTIVITY_EVIDENCE_BYTES - 32) / 2]},
        ]}, "$$ROOT", "$$REMOVE"]},
    );
    [
        lookup(TASK_ACTIVITY_TYPES, "activity", projection()),
        lookup(&["conversation_gap"], "activity_gap", projection()),
        lookup(&["turn_started"], "activity_start", start),
    ]
}

// formal: core — Read the last activity and the start of the active turn from a row at the same head. | BSON getters and Kit integer conversion | Convert the head and read the stored one as Int64. | agent_task_status::activity::rules::activity_row_current
pub fn read(
    agent: &Agent,
    row: &Document,
) -> Result<(Option<String>, Option<String>), SandboxStoreError> {
    let head =
        signed(agent.conversation.last_seq, "last sequence").map_err(SandboxStoreError::Corrupt)?;
    if !activity_row_current(row.get_i64("last_seq").ok(), head) {
        return Ok((None, None));
    }
    Ok((decode(agent, row), active_start(agent, row)))
}

// formal: core — Read the time of the row that started the active turn. | BSON decoder and Layer 2 log entry | Decode the single full row; the indexed fallback handles an incomplete or corrupt one. | agent_task_status::activity::rules::active_start_matches
fn active_start(agent: &Agent, row: &Document) -> Option<String> {
    let turn = agent.conversation.active_turn?;
    let [Bson::Document(start)] = row.get_array("activity_start").ok()?.as_slice() else {
        return None;
    };
    let entry = read_entry(start.get_document("full_start").ok()?).ok()?;
    let started = match &entry.kind {
        AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
        _ => None,
    };
    active_start_matches(
        (entry.agent_id.as_str(), entry.seq, started),
        (agent.id.as_str(), agent.conversation.last_seq, turn),
    )
    .then_some(entry.appended_at)
}

// formal: core — Decode the only row of one lookup; an empty lookup is known to be empty. | BSON decoder and Kit integer conversion | Decode the projected record and check its indexed identity with the log key rule. | agent_task_status::activity::rules::evidence_row
fn evidence(row: &Document, field: &str) -> Option<Option<TaskActivityEvidence>> {
    let values = row.get_array(field).ok()?;
    let document = values.first().and_then(Bson::as_document);
    match evidence_row(values.len(), document.is_some()) {
        EvidenceRow::Absent => return Some(None),
        EvidenceRow::Refused => return None,
        EvidenceRow::One => {}
    }
    let document = document?;
    let entry: TaskActivityEvidence = read_record(document).ok()?;
    header_matches(
        entry.agent_id.as_str(),
        signed(entry.seq, "sequence").ok()?,
        document.get_str("_id").ok(),
        document.get_str("agent_id").ok(),
        document.get_i64("seq").ok(),
    )
    .then_some(Some(entry))
}

// formal: core — Take the activity time only from three readable lookups. | Layer 2 task activity | Layer 2 compares the turn, the start and the gap of the complete evidence. | agent_task_status::activity::rules::activity_evidence
fn decode(agent: &Agent, row: &Document) -> Option<String> {
    let (entry, gap, start) = activity_evidence(
        evidence(row, "activity"),
        evidence(row, "activity_gap"),
        evidence(row, "activity_start"),
    )?;
    entry
        .timestamp(agent, start.as_ref(), gap.as_ref())
        .map(str::to_owned)
}
