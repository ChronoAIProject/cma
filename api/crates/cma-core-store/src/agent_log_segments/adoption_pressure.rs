//! Decide when to stage a legacy history selected by percentage rollout.
//! This hint never grants capacity. Publication verifies the source again.
use crate::store::{
    agent_log_codec::turn_log_document,
    agent_log_integrity::{parse_integrity, NORMAL_AGENT_LOG_BYTES, NORMAL_AGENT_LOG_ENTRIES},
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::bson::{Document, RawDocumentBuf};

// Leave room for a burst of events and for reopening while a writer is busy.
const ENTRY_TRIGGER: u64 = NORMAL_AGENT_LOG_ENTRIES * 3 / 4;
const BYTE_TRIGGER: usize = NORMAL_AGENT_LOG_BYTES * 3 / 4;

pub(super) fn needs_segment(
    row: &Document,
    current: &Agent,
    logs: &[AgentLogEntry],
) -> Result<bool, SandboxStoreError> {
    let head = current.conversation.last_seq;
    if head.saturating_add(logs.len() as u64) >= ENTRY_TRIGGER {
        return Ok(true);
    }
    let Some(summary) = parse_integrity(row)?.filter(|summary| {
        summary.bound_agent_revision == current.revision
            && summary.head_seq == head
            && summary.entry_count == head
    }) else {
        // Do not guess the size of an unmeasured legacy history.
        return Ok(true);
    };
    let mut bytes = summary.encoded_bytes;
    let mut turn = current.conversation.active_turn;
    for log in logs {
        let raw = RawDocumentBuf::try_from(&turn_log_document(log, &mut turn)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        bytes = bytes.saturating_add(raw.as_bytes().len());
        if bytes >= BYTE_TRIGGER {
            return Ok(true);
        }
    }
    Ok(bytes >= BYTE_TRIGGER)
}
