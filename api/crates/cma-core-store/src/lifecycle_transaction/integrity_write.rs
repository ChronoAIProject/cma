//! Lifecycle publication retains the full validator and exact Agent fence.

use super::publication_rules::{
    publication_write_failure, PublicationRow, PublicationWriteFailure,
};
use crate::agent_log_reader_rules::legacy_append_sequence;
use crate::conversation_checkpoint_storage::{self as checkpoint, carry_fields};
use crate::sandbox_transactions::ApplyError;
use crate::worktrees::rules::cas_matched_one;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::{signed, transactions::is_duplicate_key};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

impl CoreStore {
    /// `fields` is the encoded replacement of `next`, without its log head.
    // formal: blocked — Carry the certified checkpoint, then replace the Agent only at its captured revision and log head. | MongoDB driver, BSON and Agent aggregates | Decided by worktrees::rules::cas_matched_one. | unanswered_reads::an_agent_write_reports_the_failed_read
    pub async fn advance_lifecycle_agent(
        &self,
        current: &Agent,
        next: &Agent,
        mut fields: Document,
        integrity: Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let row = self
            .agents()
            .find_one(doc! { "_id": current.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        carry_fields(&row, current, next, &mut fields).map_err(ApplyError::Domain)?;
        fields.insert("agent_log_integrity_v1", integrity);
        fields.insert(
            "last_seq",
            Bson::Int64(
                signed(next.conversation.last_seq, "lifecycle agent log sequence")
                    .map_err(SandboxStoreError::Corrupt)
                    .map_err(ApplyError::Domain)?,
            ),
        );
        let advanced = self
            .agents()
            .update_one(
                doc! {
                    "_id": current.id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "sandbox_id": current.sandbox_id.as_str(),
                    "owner": current.owner.as_str(),
                    "revision": signed(current.revision, "lifecycle agent revision")
                        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                    "last_seq": signed(current.conversation.last_seq, "lifecycle agent log sequence")
                        .map_err(SandboxStoreError::Corrupt)
                        .map_err(ApplyError::Domain)?,
                },
                doc! { "$set": fields },
            )
            .session(session)
            .await
            .map_err(classify_aggregate_write)?;
        if cas_matched_one(advanced.matched_count) {
            Ok(())
        } else {
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }
    }

    // formal: blocked — Read the Agent row in the same transaction and splice its published text. | MongoDB driver, BSON and Agent aggregates | Decided by conversation_terminal_text::rules::closing_turn and conversation_terminal_text::rules::message_change. | unanswered_reads::an_agent_write_reports_the_failed_read
    pub async fn finish_lifecycle_text(
        &self,
        current: &Agent,
        next: &mut Agent,
        logs: &mut Vec<AgentLogEntry>,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let row = self
            .agents()
            .find_one(doc! {"_id":current.id.as_str()})
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        checkpoint::finish_published_text(&row, current, next, logs).map_err(ApplyError::Domain)
    }
}

// formal: core — Report a duplicate Agent or Sandbox key as a duplicate. | lifecycle_transaction::publication_rules::publication_write_failure
pub fn classify_aggregate_write(error: mongodb::error::Error) -> ApplyError {
    classify_write(error, PublicationRow::Aggregate)
}

// formal: core — Report a taken log position as a sequence conflict. | lifecycle_transaction::publication_rules::publication_write_failure
pub fn classify_log_write(error: mongodb::error::Error) -> ApplyError {
    classify_write(error, PublicationRow::Log)
}

// formal: core — Keep the driver error unless the write met a duplicate key. | lifecycle_transaction::publication_rules::publication_write_failure
fn classify_write(error: mongodb::error::Error, row: PublicationRow) -> ApplyError {
    match publication_write_failure(is_duplicate_key(&error), row) {
        PublicationWriteFailure::Duplicate => ApplyError::Domain(SandboxStoreError::Duplicate),
        PublicationWriteFailure::SequenceConflict => {
            ApplyError::Domain(SandboxStoreError::SequenceConflict)
        }
        PublicationWriteFailure::Driver => ApplyError::Driver(error),
    }
}

/// Number new logs directly after the captured head.
// formal: core — Give every log the position after the captured head and its offset. | agent_log_reader_rules::legacy_append_sequence
pub fn materialize_logs(
    agent: &AgentId,
    head: u64,
    kinds: &[AgentLogKind],
    appended_at: &str,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    kinds
        .iter()
        .enumerate()
        .map(|(offset, kind)| {
            let offset = u64::try_from(offset).map_err(|_| SandboxStoreError::SequenceConflict)?;
            let seq =
                legacy_append_sequence(head, offset).ok_or(SandboxStoreError::SequenceConflict)?;
            Ok(AgentLogEntry {
                agent_id: agent.clone(),
                seq,
                appended_at: appended_at.to_owned(),
                kind: kind.clone(),
            })
        })
        .collect()
}
