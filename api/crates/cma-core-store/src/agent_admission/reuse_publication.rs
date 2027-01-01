//! The publication that the binding of a reused Agent names, also after later changes of the Agent.
//! Without its rows a binding is refused, and it never selects another Agent.
use crate::agent_log_segments::{
    log_store::AgentLogs,
    publication::{request_digest, Publication, PublicationIdentity},
    read_observation::ReadPort,
    terminal::delivery_state,
    writer_readback::retained,
    TransactionLogError,
};
use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxStoreError},
    Agent, AgentLogKind,
};
use mongodb::{bson::Document, ClientSession};

use super::binding_id;

#[doc(hidden)]
pub mod rules;
use rules::{entry_queues_message, reuse_entries_fit, MessageChange};

// formal: core — Prove the publication of a reuse by its original request and its stored rows. | BSON and MongoDB driver | Accept a binding from before the segments without a publication. Take the accepted time from the binding, because a retry of the service has a new one. Also decided by agent_admission::reuse_publication::rules::reuse_entries_fit. | agent_admission::reuse_publication::rules::entry_queues_message
pub async fn require<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    admission: &AgentAdmission,
    agent: &Agent,
    row: &Document,
    binding: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), TransactionLogError> {
    let Some(value) = binding.get("log_publication") else {
        return Ok(());
    };
    let value = value.as_document().ok_or(SandboxStoreError::Conflict)?;
    let expected = Publication::read(value.clone())?;
    let request = PublicationIdentity {
        key: format!("reuse:{}", binding_id(admission)?),
        fingerprint: request_digest(&admission.fingerprint()?)?,
        appended_at: expected.appended_at.clone(),
    };
    expected.matches_request(agent, &request)?;
    if !reuse_entries_fit(expected.expected_seq, expected.last_seq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let entries = Box::pin(retained(store, &expected, agent, row, session, snapshot)).await?;
    for entry in &entries {
        if !entry_queues_message(message_change(&entry.kind)) {
            return Err(SandboxStoreError::Conflict.into());
        }
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Name the first message state that a log entry reports. | Layer 2 log entry | The state and the recovery generation are copied, and every other entry reports none. | agent_reuse_publication::only_the_queued_first_message_is_a_reuse
pub fn message_change(kind: &AgentLogKind) -> Option<MessageChange> {
    match kind {
        AgentLogKind::FirstMessageChanged {
            state,
            recovery_generation,
        } => Some(MessageChange {
            state: delivery_state(*state),
            recovery: *recovery_generation,
        }),
        _ => None,
    }
}
