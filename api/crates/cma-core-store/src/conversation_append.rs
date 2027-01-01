//! The Agent row that one conversation append may replace.

use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    store::{AgentConversationMutation, SandboxStoreError},
    Agent,
};
use mongodb::bson::{doc, Document};

use crate::DOCUMENT_SCHEMA_VERSION;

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
