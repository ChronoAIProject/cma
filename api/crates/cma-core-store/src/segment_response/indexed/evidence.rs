//! Each answer is read from evidence of its own kind. A record of another kind is no evidence.
use super::*;
use crate::agent_log_segments::evidence::read_evidence;
use layer2_core::sandbox::{agent_output_index::AgentTurnOutputIndex, AgentLogTurnFacts};

type Found<T> = Result<Option<T>, SandboxStoreError>;

impl<P: ReadPort> Reader<P> {
    // formal: no decision — Read under the captured head and in its snapshot.
    async fn record(&mut self, kind: &'static str, key: &str) -> Found<EvidenceRecord> {
        let head = self.captured.active_head();
        self.store
            .evidence_record(head, kind, key, &mut self.session)
            .await
    }

    // formal: blocked — Take only a tool output. | Layer 2 evidence types | The type has no form in the proof. The caller compares the call and the turn. | segment_response_reader::a_record_of_another_kind_is_no_evidence
    pub(super) async fn tool_evidence(&mut self, key: &str) -> Found<AgentToolOutputState> {
        Ok(match self.record("tool_output", key).await? {
            Some(EvidenceRecord::ToolOutput { tool }) => Some(tool),
            _ => None,
        })
    }

    // formal: blocked — Take only the facts of a turn. | Layer 2 evidence types | The type has no form in the proof. segment_indexed_turn checks the facts. | segment_response_reader::a_record_of_another_kind_is_no_evidence
    pub(super) async fn turn_evidence(&mut self, turn: u64) -> Found<Box<AgentLogTurnFacts>> {
        Ok(match self.record("turn", &turn.to_string()).await? {
            Some(EvidenceRecord::Turn { facts }) => Some(facts),
            _ => None,
        })
    }

    // formal: blocked — Take only the output index of a turn. | Layer 2 evidence types | The type has no form in the proof. segment_indexed_turn checks the index. | segment_response_reader::a_record_of_another_kind_is_no_evidence
    pub(super) async fn index_evidence(&mut self, turn: u64) -> Found<AgentTurnOutputIndex> {
        Ok(match self.record("turn_output", &turn.to_string()).await? {
            Some(EvidenceRecord::TurnOutput { index }) => Some(index),
            _ => None,
        })
    }
}

/// Read one stored row as a change of the output.
// formal: blocked — Take only a checked change. | Layer 2 evidence types | read_evidence checks the row, its head and its key. The type has no form in the proof. | segment_response_reader::a_change_is_read_only_from_its_own_row
pub(super) fn output_change(head: &Head, key: &str, row: Document) -> Found<AgentOutputChange> {
    Ok(match read_evidence(head, "output_change", key, row)? {
        EvidenceRecord::OutputChange { change } => Some(change),
        _ => None,
    })
}
