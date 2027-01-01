//! What one retry of a control writes into the row and the log of its Agent.
use super::{rules::published_end, RETRY_FIELD};
use crate::{
    agent_log_codec::turn_log_document, agent_log_segments::publication::result_digest,
    conversation_checkpoint_storage::carry_fields,
    sandbox_storage::agent_records::agent_replacement_fields,
};
use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, AgentLogEntry,
};
use mongodb::bson::{doc, Bson, Document, RawDocumentBuf};

// formal: blocked — Encode the new entries in their order, each with the turn that the entries before it left. | BSON raw document and Layer 2 log entry | The codec of the log carries the turn from one entry to the next. | control_retry_record::the_new_entries_keep_their_turn
pub fn encode_retry_pending(
    agent: &Agent,
    logs: &[AgentLogEntry],
) -> Result<Vec<RawDocumentBuf>, SandboxStoreError> {
    let mut active_turn = agent.conversation.active_turn;
    logs.iter()
        .map(|entry| {
            RawDocumentBuf::try_from(&turn_log_document(entry, &mut active_turn)?)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        })
        .collect()
}

/// Return the receipt of this retry, the fields of the next Agent with it and the last published position.
// formal: core — Name the last entry of this retry, or the observed one when it writes none. | BSON encoder and Layer 2 Agent | Encode the observed entry, the published one and the numbers of the lease; a number above the signed range is corruption. | agent_control_retry::rules::published_end
pub fn retry_publication_fields(
    agent: &Agent,
    next: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed_tail: Option<&AgentLogEntry>,
    logs: &[AgentLogEntry],
    failure_class: &str,
) -> Result<(Document, Document, i64), SandboxStoreError> {
    let tail_digest = observed_tail.map(result_digest).transpose()?;
    let published_digest = published_end(logs.last(), observed_tail)
        .map(result_digest)
        .transpose()?;
    let signed = |value, label| signed(value, label).map_err(SandboxStoreError::Corrupt);
    let published_seq = signed(next.conversation.last_seq, "published retry sequence")?;
    let receipt = doc! {
        "operation_id": &lease.op_id,
        "originating_fence": signed(lease.originating_fence(), "Agent control origin")?,
        "write_fence": signed(lease.op_fence, "Agent control fence")?,
        "revision": signed(next.revision, "Agent retry revision")?,
        "tail_seq": signed(agent.conversation.last_seq, "Agent log sequence")?,
        "tail_digest": tail_digest.map(Bson::Binary), "failure_class": failure_class,
        "published_tail_seq": published_seq, "published_tail_digest": published_digest.map(Bson::Binary),
        "attempts": i64::from(next.work.attempts), "ready_at": &next.work.ready_at,
    };
    let mut fields = agent_replacement_fields(next)?;
    fields.insert(RETRY_FIELD, &receipt);
    carry_fields(row, agent, next, &mut fields)?;
    Ok((receipt, fields, published_seq))
}
