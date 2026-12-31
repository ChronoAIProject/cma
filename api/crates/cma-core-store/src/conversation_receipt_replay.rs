//! Exact legacy receipt comparison after collecting the authoritative snapshot.
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};

use crate::CoreStore;

mod rules;

#[cfg(verus_keep_ghost)]
include!("conversation_receipt_replay/client_exports_spec.rs");

// formal: core — Project the exact Agent key into the MongoDB BSON filter. | conversation_receipt_replay::rules::receipt_agent_query
pub fn receipt_agent_filter(agent: &AgentId) -> Document {
    let (field, id) = rules::receipt_agent_query(agent.as_str());
    doc! { (field): id }
}

impl CoreStore {
    // formal: blocked — MongoDB Collection and ClientSession use the verified Agent filter, retain snapshot read concern and decode only the returned row. | conversation_receipt_replay::rules::receipt_agent_query
    pub async fn read_conversation_receipt_agent(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
        decode: impl FnOnce(&Document) -> Result<Agent, SandboxStoreError> + Send,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.agents()
            .find_one(receipt_agent_filter(agent))
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(decode)
            .transpose()
    }
}

// formal: core — The caller retains rows at or after the original receipt's first sequence. | conversation_receipt_replay::rules::receipt_includes
pub fn includes(sequence: u64, first: u64) -> bool {
    rules::receipt_includes(sequence, first)
}

// formal: core — Compare the original receipt's tail and each observed log entry in order. | conversation_receipt_replay::rules::receipt_progress
pub fn logs_match(
    logs: &[AgentLogEntry],
    receipt: &[AgentLogEntry],
    head: u64,
) -> Result<bool, SandboxStoreError> {
    if !rules::receipt_tail_matches(
        head,
        receipt.last().map(|entry| entry.seq),
        logs.len(),
        receipt.len(),
    ) {
        return Ok(false);
    }
    let mut state = rules::ReceiptState::Exact;
    for (observed, expected) in logs.iter().zip(receipt) {
        state = rules::receipt_progress(
            state,
            rules::ReceiptRow {
                observed: observed.seq,
                expected: expected.seq,
                content_matches: observed.seq == expected.seq && observed == expected,
            },
        );
        if state != rules::ReceiptState::Exact {
            break;
        }
    }
    match state {
        rules::ReceiptState::Exact => Ok(true),
        rules::ReceiptState::Missing => Ok(false),
        rules::ReceiptState::Conflicting => Err(SandboxStoreError::SequenceConflict),
    }
}
