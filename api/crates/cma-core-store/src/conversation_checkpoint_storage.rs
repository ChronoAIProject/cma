//! Private assistant assembly and exact update receipt on the Agent document.

use std::future::Future;

use cma_kit_mongo::{record_bson, signed};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::{AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogEntry,
    },
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::CoreStore;

pub mod rules;

use rules::{
    fields as checkpoint_fields, may_reopen, CheckpointAnchor, FieldWrite, PublicationKind,
    SuccessorAnchor,
};

pub enum CheckpointWriteError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    Write(mongodb::error::Error),
}

pub trait CheckpointWritePort: Sync {
    fn lease_record(&self, row: &Document, update_id: &str) -> Document;

    fn verify_source(
        &self,
        current: &Agent,
        row: &Document,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), CheckpointWriteError>> + Send;

    fn envelope_filter(
        &self,
        current: &Agent,
        row: &Document,
    ) -> Result<Document, SandboxStoreError>;

    fn write_guarded(
        &self,
        current: &Agent,
        generation: u64,
        filter: Document,
        update: Document,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool, CheckpointWriteError>> + Send;
}

pub const FIELD: &str = "agent_message_checkpoint";
pub const LEASE_FIELD: &str = "agent_message_checkpoint_lease";

#[derive(Clone, Copy)]
pub enum Publication<'a> {
    Live(&'a AgentMessageCheckpoint),
    Settlement(&'a AgentMessageCheckpoint),
}

impl Publication<'_> {
    // formal: core — Apply the lease and checkpoint field plan while preserving BSON insertion order. | conversation_checkpoint_storage::rules::fields
    pub fn install(
        self,
        row: &Document,
        fields: &mut Document,
        lease_record: impl Fn(&Document, &str) -> Document,
    ) -> Result<(), SandboxStoreError> {
        let (kind, value) = match self {
            Self::Live(value) => (PublicationKind::Live, value),
            Self::Settlement(value) => (PublicationKind::Settlement, value),
        };
        let (lease, checkpoint) = checkpoint_fields(kind);
        for write in lease.into_iter().chain([checkpoint]) {
            match write {
                FieldWrite::Lease => {
                    fields.insert(LEASE_FIELD, lease_record(row, &value.update_id));
                }
                FieldWrite::Checkpoint => set_field(fields, value)?,
            }
        }
        Ok(())
    }
}

// formal: open — Specify the validated checkpoint field insertion and encoding refusal.
pub fn set_field(
    fields: &mut Document,
    value: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    value.validate()?;
    let encoded = record_bson(value).map_err(SandboxStoreError::Corrupt)?;
    fields.insert(FIELD, encoded);
    Ok(())
}

// formal: open — Prove which certified anchor is retained on an Agent replacement.
pub fn carry_fields(
    row: &Document,
    current: &Agent,
    next: &Agent,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(checkpoint) = read(row)?.and_then(|value| value.advance(current, next)) {
        fields.insert(
            FIELD,
            record_bson(&checkpoint).map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(())
}

// formal: open — Prove the retained field extraction and checked optional decode.
pub fn read(row: &Document) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let checkpoint: AgentMessageCheckpoint = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| SandboxStoreError::Corrupt("invalid agent message checkpoint".into()))?;
    checkpoint.validate()?;
    Ok(Some(checkpoint))
}

/// Only output that carries into the verified successor can pin its attachment.
// formal: open — The domain checkpoint advance must prove which anchor it retains before may_reopen checks that anchor.
pub fn reopened_stream(
    row: &Document,
    current: &Agent,
    next: &Agent,
    target_generation: u64,
) -> Result<Option<String>, SandboxStoreError> {
    Ok(read(row)?
        .and_then(|checkpoint| checkpoint.advance(current, next))
        .filter(|checkpoint| {
            may_reopen(
                CheckpointAnchor {
                    conversation: &checkpoint.native_conversation_id,
                    generation: checkpoint.runtime_generation,
                    turn: checkpoint.active_turn,
                    sequence: checkpoint.after_seq,
                },
                SuccessorAnchor {
                    conversation: next.conversation.conversation_id.as_deref(),
                    generation: next.conversation.runtime_generation,
                    turn: next.conversation.active_turn,
                    sequence: next.conversation.last_seq,
                },
                target_generation,
            )
        })
        .and_then(|checkpoint| checkpoint.output)
        .map(|output| output.stream_id))
}

// formal: core — Apply the terminal text decision using the retained checkpoint decoder. | conversation_terminal_text::rules::message_change
pub fn finish_published_text(
    row: &Document,
    current: &Agent,
    next: &mut Agent,
    logs: &mut Vec<AgentLogEntry>,
) -> Result<(), SandboxStoreError> {
    crate::conversation_terminal_text::finish_published_text(|| read(row), current, next, logs)
}

impl CoreStore {
    // formal: open — Prove the field projection from the optional snapshot.
    pub async fn load_message_checkpoint(
        &self,
        id: &AgentId,
        decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    ) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
        Ok(self
            .load_message_snapshot(id, decode_agent)
            .await?
            .and_then(|snapshot| snapshot.checkpoint))
    }

    // formal: open — Prove the identity filter and pairing of the Agent and checkpoint decode.
    pub async fn load_message_snapshot(
        &self,
        id: &AgentId,
        decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    ) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
        self.agents()
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(|row| {
                Ok(layer2_core::sandbox::store::AgentMessageSnapshot {
                    agent: decode_agent(row)?,
                    checkpoint: read(row)?,
                })
            })
            .transpose()
    }

    // formal: open — Prove whether the existing snapshot requires an update.
    pub async fn carry_message_checkpoint(
        &self,
        row: &Document,
        current: &Agent,
        next: &Agent,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        if let Some(checkpoint) = read(row).map_err(CheckpointWriteError::Domain)? {
            let carried = checkpoint.advance(current, next);
            self.write_message_checkpoint(next, carried.as_ref(), session, port)
                .await?;
        }
        Ok(())
    }

    // formal: open — Prove the row lookup identity for the guarded checkpoint write.
    pub async fn write_message_checkpoint(
        &self,
        current: &Agent,
        checkpoint: Option<&AgentMessageCheckpoint>,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        let row = self
            .agents()
            .find_one(doc! {"_id":current.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(CheckpointWriteError::Driver)?
            .ok_or(CheckpointWriteError::Domain(SandboxStoreError::NotFound))?;
        self.write_message_checkpoint_from_row(current, &row, checkpoint, session, port)
            .await
    }

    /// Only use a row read in this transaction whose aggregate has not been mutated.
    /// Publication may change the format/head as well as revision and last_seq.
    // formal: open — Prove the set and unset field plans before the guarded update.
    pub async fn write_message_checkpoint_from_row(
        &self,
        current: &Agent,
        row: &Document,
        checkpoint: Option<&AgentMessageCheckpoint>,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        let update = match checkpoint {
            Some(checkpoint) => {
                let mut fields = Document::new();
                Publication::Live(checkpoint)
                    .install(row, &mut fields, |row, id| port.lease_record(row, id))
                    .map_err(CheckpointWriteError::Domain)?;
                doc! { "$set": fields }
            }
            None => doc! { "$unset": { FIELD: "", LEASE_FIELD: "" } },
        };
        self.write_message_checkpoint_metadata(current, row, update, session, port)
            .await
    }

    // formal: open — Prove the generation fence, detached clear, and exact write result.
    pub async fn write_message_checkpoint_metadata(
        &self,
        current: &Agent,
        row: &Document,
        update: Document,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        port.verify_source(current, row, session).await?;
        let mut filter = port
            .envelope_filter(current, row)
            .map_err(CheckpointWriteError::Domain)?;
        filter.insert(
            "record.conversation.last_seq",
            signed(current.conversation.last_seq, "checkpoint sequence")
                .map_err(|error| CheckpointWriteError::Domain(SandboxStoreError::Corrupt(error)))?,
        );
        filter.insert("channel_history_seal", doc! {"$exists":false});
        if let Some(generation) = current.conversation.runtime_generation {
            return if port
                .write_guarded(current, generation, filter, update, session)
                .await?
            {
                Ok(())
            } else {
                Err(CheckpointWriteError::Domain(SandboxStoreError::Conflict))
            };
        }
        // A retained checkpoint can be cleared while the conversation is detached.
        if update.contains_key("$unset") {
            filter.insert("record.conversation.runtime_generation", Bson::Null);
            let result = self
                .agents()
                .update_one(filter, update)
                .session(session)
                .await
                .map_err(CheckpointWriteError::Write)?;
            if result.matched_count == 1 {
                return Ok(());
            }
        }
        Err(CheckpointWriteError::Domain(SandboxStoreError::Conflict))
    }
}
