//! Core Store forwarding for Agent checkpoints, and the steps that their writes take from the application.

use cma_core_store::checkpoint_replay_authority::checkpoint_lease_record;
use cma_core_store::conversation_checkpoint_storage::{CheckpointWriteError, CheckpointWritePort};
#[cfg(test)]
use cma_core_store::conversation_publication::checkpoint_refusal;
use cma_core_store::guarded::{
    side_write_with_generation_where, GuardedWriteError, RuntimeGenerationField, TransitionOutcome,
};
use layer2_core::sandbox::store::AgentMessageCheckpoint;
use mongodb::{bson::Document, ClientSession};

use super::*;

pub(in crate::store) use cma_core_store::agent_log_segments::conversation::checkpoint::Authority;
pub(in crate::store) use cma_core_store::conversation_checkpoint_storage::{
    carry_fields, finish_published_text, read, reopened_stream, FIELD,
};
#[cfg(test)]
pub(in crate::store) use cma_core_store::{
    checkpoint_replay_authority::{replay, replay_at_anchor},
    conversation_checkpoint_storage::{set_field, LEASE_FIELD},
};

pub(super) async fn load(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    store.core().load_message_checkpoint(id, read_agent).await
}

pub(super) async fn load_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
    store.core().load_message_snapshot(id, read_agent).await
}

#[cfg(test)]
pub(in crate::store) async fn write_from_row(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    checkpoint: Option<&AgentMessageCheckpoint>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .write_message_checkpoint_from_row(current, row, checkpoint, session, store)
        .await
        .map_err(|error| checkpoint_refusal(error).into())
}

impl CheckpointWritePort for MongoSandboxStore {
    fn lease_record(&self, row: &Document, update_id: &str) -> Document {
        checkpoint_lease_record(row, update_id)
    }

    async fn verify_source(
        &self,
        current: &Agent,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<(), CheckpointWriteError> {
        super::super::agent_log_segments::ordinary::source(self.logs(), current, row, session)
            .await
            .map(|_| ())
            .map_err(|error| match error {
                TransactionLogError::Domain(error) => CheckpointWriteError::Domain(error),
                TransactionLogError::Driver(error) => CheckpointWriteError::Driver(error),
            })
    }

    fn envelope_filter(
        &self,
        current: &Agent,
        row: &Document,
    ) -> Result<Document, SandboxStoreError> {
        super::super::agent_capacity_recovery::source::envelope_filter(current, row)
    }

    async fn write_guarded(
        &self,
        current: &Agent,
        generation: u64,
        filter: Document,
        update: Document,
        session: &mut ClientSession,
    ) -> Result<bool, CheckpointWriteError> {
        let result = side_write_with_generation_where(
            &self.agents,
            session,
            current.id.as_str(),
            RuntimeGenerationField::AgentConversation,
            generation,
            filter,
            update,
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => CheckpointWriteError::Write(error),
            GuardedWriteError::Invalid(detail) => {
                CheckpointWriteError::Domain(SandboxStoreError::Corrupt(detail))
            }
        })?;
        Ok(matches!(result, TransitionOutcome::Applied))
    }
}
