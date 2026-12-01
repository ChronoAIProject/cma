//! BSON envelope helpers shared by the Agent-log readers and writers.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};
use mongodb::bson::{doc, Bson, Document};

use super::sandbox_mongo::{
    i64_field_matches, read_record, record_bson, signed, string_field_matches,
    DOCUMENT_SCHEMA_VERSION,
};

pub(super) fn log_id(id: &AgentId, seq: u64) -> String {
    format!("{}:{seq:020}", id.as_str())
}

pub(super) fn log_document(entry: &AgentLogEntry) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": log_id(&entry.agent_id, entry.seq),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "agent_id": entry.agent_id.as_str(),
        "seq": signed(entry.seq, "agent log sequence").map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(entry).map_err(SandboxStoreError::Corrupt)?,
    })
}

pub(super) fn turn_log_document(
    entry: &AgentLogEntry,
    active_turn: &mut Option<u64>,
) -> Result<Document, SandboxStoreError> {
    let mut row = log_document(entry)?;
    if let AgentLogKind::TurnStarted { turn_sequence, .. } = entry.kind {
        if turn_sequence != entry.seq {
            return Err(SandboxStoreError::SequenceConflict);
        }
        *active_turn = Some(turn_sequence);
    }
    if let Some(turn) = *active_turn {
        let ordinal = entry
            .seq
            .checked_sub(turn)
            .and_then(|offset| offset.checked_add(1))
            .ok_or(SandboxStoreError::SequenceConflict)?;
        row.insert("turn_id", turn.to_string());
        row.insert(
            "seq_no",
            signed(ordinal, "turn log sequence").map_err(SandboxStoreError::Corrupt)?,
        );
    }
    match &entry.kind {
        AgentLogKind::TurnCompleted { .. }
        | AgentLogKind::TurnFailed { .. }
        | AgentLogKind::TurnInterrupted { .. }
        | AgentLogKind::Stopped { .. }
        | AgentLogKind::Deleted => *active_turn = None,
        _ => {}
    }
    Ok(row)
}

pub(super) fn read_entry(document: &Document) -> Result<AgentLogEntry, SandboxStoreError> {
    let entry: AgentLogEntry = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let seq = signed(entry.seq, "agent log sequence").map_err(SandboxStoreError::Corrupt)?;
    if !string_field_matches(document, "_id", &log_id(&entry.agent_id, entry.seq))
        || !string_field_matches(document, "agent_id", entry.agent_id.as_str())
        || !i64_field_matches(document, "seq", seq)
    {
        return Err(SandboxStoreError::Corrupt(
            "agent log query fields disagree with its record".into(),
        ));
    }
    let ordinal = match document.get("seq_no") {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        None | Some(Bson::Null) => None,
        _ => return Err(SandboxStoreError::SequenceConflict),
    };
    if let Some(ordinal) = ordinal {
        let turn = document.get_str("turn_id").ok().and_then(|value| {
            let turn = value.parse::<u64>().ok()?;
            (turn > 0 && turn.to_string() == value).then_some(turn)
        });
        if ordinal < 1
            || turn.and_then(|turn| turn.checked_add(ordinal as u64 - 1)) != Some(entry.seq)
        {
            return Err(SandboxStoreError::SequenceConflict);
        }
        if matches!(entry.kind, AgentLogKind::TurnStarted { turn_sequence, .. }
            if ordinal != 1 || Some(turn_sequence) != turn)
        {
            return Err(SandboxStoreError::SequenceConflict);
        }
    }
    Ok(entry)
}

#[cfg(test)]
pub(super) fn verify_complete_log(
    agent_id: &AgentId,
    last_seq: u64,
    logs: &[AgentLogEntry],
) -> Result<(), SandboxStoreError> {
    let expected_len =
        usize::try_from(last_seq).map_err(|_| SandboxStoreError::SequenceConflict)?;
    if logs.len() != expected_len
        || logs
            .iter()
            .enumerate()
            .any(|(offset, entry)| entry.agent_id != *agent_id || entry.seq != offset as u64 + 1)
    {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(())
}
