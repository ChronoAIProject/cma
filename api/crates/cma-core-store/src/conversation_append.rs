//! The log entries of one conversation append and the Agent row that it may replace.

use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    store::{AgentConversationMutation, SandboxStoreError},
    Agent, AgentLogEntry,
};
use mongodb::bson::{doc, Document};

use crate::{conversation_terminal_text::rules::next_sequence, DOCUMENT_SCHEMA_VERSION};

/// Number the log entries of an append after the last sequence that it expects.
// formal: core — Give each entry the sequence after the one before it, without a gap or a wraparound. | Layer 2 Agent log entry | Each entry keeps its content, its Agent and the time of the append. | conversation_terminal_text::rules::next_sequence
pub fn conversation_logs(
    mutation: &AgentConversationMutation,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let mut seq = mutation.expected_last_seq;
    let mut entries = Vec::with_capacity(mutation.agent_logs.len());
    for kind in &mutation.agent_logs {
        seq = next_sequence(seq).ok_or(SandboxStoreError::SequenceConflict)?;
        entries.push(AgentLogEntry {
            agent_id: mutation.agent.id.clone(),
            seq,
            appended_at: mutation.appended_at.clone(),
            kind: kind.clone(),
        });
    }
    Ok(entries)
}

/// Match the Agent row only while it is still the row that the append was made for.
// formal: blocked — Match the expected revision and sequence, the runtime generation, the conversation, the status and the exact operation lease of the row that was read. | BSON document | The verifier does not see the document; the test fixes the exact filter, with and without a lease, and each refused value. | conversation_append::an_append_replaces_only_the_agent_row_that_was_read
pub fn append_filter(
    current: &Agent,
    row: &Document,
    mutation: &AgentConversationMutation,
) -> Result<Document, SandboxStoreError> {
    let revision = signed(mutation.expected_agent_revision, "agent revision")
        .map_err(|_| SandboxStoreError::Conflict)?;
    let last_seq = signed(mutation.expected_last_seq, "agent log sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    let operation_lease = row
        .get("op_lease")
        .cloned()
        .unwrap_or_else(|| doc! { "$exists": false }.into());
    let generation = signed(mutation.runtime_generation, "Agent output generation")
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "last_seq": last_seq,
        "record.conversation.last_seq": last_seq,
        "record.conversation.runtime_generation": generation,
        "record.conversation.conversation_id": &current.conversation.conversation_id,
        "op_lease": operation_lease,
        "status": current.status.name(),
        "channel_history_seal": { "$exists": false },
    })
}
