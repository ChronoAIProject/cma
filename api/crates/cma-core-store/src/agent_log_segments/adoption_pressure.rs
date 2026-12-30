//! Decide when to stage a legacy history selected by percentage rollout.
//! This hint never grants capacity. Publication verifies the source again.
use crate::agent_log_storage::parse_integrity;
use layer2_core::sandbox::{
    store::{SandboxStoreError, NORMAL_AGENT_LOG_ENTRIES},
    Agent, AgentLogEntry,
};
use mongodb::bson::{Document, RawDocumentBuf};

pub mod rules;
use rules::reaches_entry_trigger;

// Leave room for a burst of events and for reopening while a writer is busy.
const ENTRY_TRIGGER: u64 = NORMAL_AGENT_LOG_ENTRIES * 3 / 4;
const BYTE_TRIGGER: usize = super::NORMAL_AGENT_LOG_BYTES * 3 / 4;

// formal: blocked — Read retained BSON integrity and measure each encoded row in the original order.
pub fn needs_segment(
    row: &Document,
    current: &Agent,
    logs: &[AgentLogEntry],
    mut encode: impl FnMut(&AgentLogEntry, &mut Option<u64>) -> Result<Document, SandboxStoreError>,
) -> Result<bool, SandboxStoreError> {
    let head = current.conversation.last_seq;
    if reaches_entry_trigger(head, logs.len() as u64, ENTRY_TRIGGER) {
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
        let raw = RawDocumentBuf::try_from(&encode(log, &mut turn)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        bytes = bytes.saturating_add(raw.as_bytes().len());
        if bytes >= BYTE_TRIGGER {
            return Ok(true);
        }
    }
    Ok(bytes >= BYTE_TRIGGER)
}
