//! Output evidence uses the same captured transaction and Agent/head CAS.
use super::{
    output_rules::{
        follows_batch, opens_output_row, original_row, output_index_current, output_within,
        OriginalRow,
    },
    *,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_segments::{
        corrupt,
        evidence::{self, EvidenceRecord},
        output_record_rules::{stored_tool_row, ToolRow},
        projection_output,
    },
    session_point::find_in_session,
};
use layer2_core::sandbox::agent_output_index::{
    AgentOutputTool, AgentToolOutputState, AgentTurnOutputIndex,
};
use mongodb::{bson::doc, ClientSession, Collection};
use std::collections::BTreeMap;

/// Every evidence row that was read before the first write, by its identity.
type Originals = BTreeMap<String, Option<Document>>;

// formal: core — Follow the output of a batch from the stored index and write each change once. | BSON, output index and BTreeMap | Read each original row at most once on the caller's transaction and fold the entries in order. | agent_log_segments::writer_commit::output_rules::opens_output_row
pub(super) async fn plan<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    captured: &CapturedLog<TransactionIdentity>,
    before: &Head,
    after: &Head,
    logs: &[AgentLogEntry],
) -> Result<Vec<planning::EvidenceWrite>, TransactionLogError> {
    let evidence = &store.segments.evidence;
    let mut cache = Originals::new();
    let mut writes = BTreeMap::<String, planning::EvidenceWrite>::new();
    let mut index = if let Some(turn) = captured.projection().latest_turn {
        let key = turn.to_string();
        let row = original(
            evidence,
            scope.session(),
            before,
            "turn_output",
            &key,
            &mut cache,
        )
        .await?
        .ok_or_else(corrupt)?;
        let index = turn_index(evidence::read_evidence(before, "turn_output", &key, row)?);
        let covered = index.as_ref().map(|index| index.through_sequence);
        if !output_index_current(covered, captured.through()) {
            return Err(corrupt().into());
        }
        index
    } else {
        None
    };
    for entry in logs {
        let call = projection_output::call_id(entry);
        let tool = if let (Some(index), Some(call)) = (&index, call) {
            let key = projection_output::tool_key(index.turn_sequence, call);
            let id = evidence::identity(before, "tool_output", &key);
            let (head, row) = if let Some(write) = writes.get(&id) {
                (after, Some(write.after.clone()))
            } else {
                let session = scope.session();
                (
                    before,
                    original(evidence, session, before, "tool_output", &key, &mut cache).await?,
                )
            };
            stored_tool(head, &key, row)?
        } else {
            None
        };
        let supplied = supplied_tool(call, tool.as_ref());
        for row in projection_output::fold(after, &mut index, entry, supplied)? {
            let id = row.get_str("_id").map_err(|_| corrupt())?.to_owned();
            let kind = row.get_str("kind").map_err(|_| corrupt())?;
            if let Some(write) = writes.get_mut(&id) {
                if !follows_batch(kind) {
                    return Err(corrupt().into());
                }
                write.after = row;
            } else {
                let key = row.get_str("entity_key").map_err(|_| corrupt())?;
                let session = scope.session();
                let old = original(evidence, session, before, kind, key, &mut cache).await?;
                // Immutable changes may never be overwritten, even on a retry.
                // Retry settlement uses the original publication receipt.
                let turn = index.as_ref().map(|index| index.turn_sequence);
                if !opens_output_row(kind, old.as_ref(), turn, captured.through()) {
                    return Err(corrupt().into());
                }
                writes.insert(
                    id,
                    planning::EvidenceWrite {
                        before: old,
                        after: row,
                    },
                );
            }
        }
    }
    if !output_within(writes.len(), cache.len()) {
        return Err(corrupt().into());
    }
    Ok(writes.into_values().collect())
}

#[doc(hidden)]
// formal: blocked — Read the index of a stored turn output and of no other record. | Stored evidence of Layer 2 types | Decided by output_rules::output_index_current from this view. | agent_log_writer_commit::stored_output_rows_are_seen_as_their_own_kind
pub fn turn_index(record: EvidenceRecord) -> Option<AgentTurnOutputIndex> {
    match record {
        EvidenceRecord::TurnOutput { index } => Some(index),
        _ => None,
    }
}

#[doc(hidden)]
// formal: core — Decode a stored tool row and pass its record under its own kind. | Stored evidence of Layer 2 types | Every value is passed as stored and the answer is returned unchanged. | agent_log_segments::output_record_rules::stored_tool_row
pub fn stored_tool(
    head: &Head,
    key: &str,
    row: Option<Document>,
) -> Result<Option<AgentToolOutputState>, SandboxStoreError> {
    let record = row
        .map(|row| evidence::read_evidence(head, "tool_output", key, row))
        .transpose()?;
    match stored_tool_row(record.map(projection_output::tool_case)) {
        ToolRow::Absent => Ok(None),
        ToolRow::Stored(tool) => Ok(Some(tool)),
        ToolRow::Refused => Err(corrupt()),
    }
}

#[doc(hidden)]
// formal: blocked — Tell the output fold if the entry has a tool call and if its row is stored. | Layer 2 output index | The fold decides from these three cases. | agent_log_writer_commit::stored_output_rows_are_seen_as_their_own_kind
pub fn supplied_tool<'a>(
    call: Option<&str>,
    tool: Option<&'a AgentToolOutputState>,
) -> AgentOutputTool<'a> {
    match (call, tool) {
        (Some(_), Some(tool)) => AgentOutputTool::Stored(tool),
        (Some(_), None) => AgentOutputTool::Absent,
        (None, _) => AgentOutputTool::None,
    }
}

// formal: core — Read one original row once, bind it to its head and key, and keep its absence. | MongoDB driver and BTreeMap | Keep the row under its derived identity. | agent_log_segments::writer_commit::output_rules::original_row
async fn original(
    evidence: &Collection<Document>,
    session: &mut ClientSession,
    head: &Head,
    kind: &str,
    key: &str,
    cache: &mut Originals,
) -> Result<Option<Document>, TransactionLogError> {
    let id = evidence::identity(head, kind, key);
    if let OriginalRow::Kept(row) = original_row(cache.get(&id)) {
        return Ok(row.clone());
    }
    let row = find_in_session(evidence, doc! {"_id":&id}, session, false)
        .await
        .map_err(TransactionLogError::Driver)?;
    if let Some(row) = &row {
        evidence::read_evidence(head, kind, key, row.clone())?;
    }
    cache.insert(id, row.clone());
    Ok(row)
}
