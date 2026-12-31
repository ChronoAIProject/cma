//! Validate and append the exact ordered lifecycle log batch.

use cma_kit_mongo::{signed, transactions::is_duplicate_key};
use layer2_core::sandbox::store::{AgentWorkMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry};
use mongodb::bson::{doc, Document, RawDocumentBuf};
use mongodb::ClientSession;

use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::agent_log_segments::TransactionLogError;
use crate::CoreStore;

pub mod rules;

// formal: core — Number the original entries after the current head. | Layer 2 Agent | Validate the proposed conversation first, then keep the entry order. | agent_worker_transaction::publication_log::rules::log_position
pub fn final_agent_and_logs(
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> Result<(Agent, Vec<AgentLogEntry>), TransactionLogError> {
    let final_agent = mutation.agent.clone();
    final_agent
        .validate_conversation()
        .map_err(|_| TransactionLogError::Domain(SandboxStoreError::Conflict))?;
    let mut logs = Vec::with_capacity(mutation.agent_logs.len());
    for (offset, kind) in mutation.agent_logs.iter().enumerate() {
        logs.push(AgentLogEntry {
            agent_id: final_agent.id.clone(),
            seq: rules::log_position(current.conversation.last_seq, offset),
            appended_at: mutation.appended_at.clone(),
            kind: kind.clone(),
        });
    }
    Ok((final_agent, logs))
}

// formal: blocked — Report an occupied sequence as the sequence conflict and keep every other error. | MongoDB error types | Decided by cma_kit_mongo::transactions::rules::duplicate_key. | publication_log::an_occupied_sequence_is_a_sequence_conflict
pub fn append_error(error: mongodb::error::Error) -> TransactionLogError {
    if is_duplicate_key(&error) {
        TransactionLogError::Domain(SandboxStoreError::SequenceConflict)
    } else {
        TransactionLogError::Driver(error)
    }
}

impl CoreStore {
    /// Append the prepared rows in order on the caller's session.
    // formal: blocked — Insert one row after another and stop at the first classified error. | MongoDB driver | The driver inserts in the supplied order and session. | publication_log::an_occupied_sequence_is_a_sequence_conflict
    pub async fn insert_log_batch(
        &self,
        logs: &[RawDocumentBuf],
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        for entry in logs {
            self.agent_log_rows()
                .clone_with_type::<RawDocumentBuf>()
                .insert_one(entry)
                .session(&mut *session)
                .await
                .map_err(append_error)?;
        }
        Ok(())
    }

    /// Store the reconnection clock beside the exact Agent revision on the caller's session.
    // formal: core — Require the one Agent at its published revision. | MongoDB | Update by identity and revision. | agent_access_requests::worker_rules::exactly_one_match
    pub async fn write_recovery_activity(
        &self,
        agent: &Agent,
        update: Document,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let result = self
            .agents()
            .update_one(
                doc! {
                    "_id": agent.id.as_str(),
                    "revision": signed(agent.revision, "connection recovery revision")
                        .map_err(SandboxStoreError::Corrupt)?,
                },
                update,
            )
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?;
        if !exactly_one_match(result.matched_count) {
            return Err(TransactionLogError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }
}
