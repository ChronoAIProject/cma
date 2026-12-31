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
pub use rules::{FIELD, LEASE_FIELD};

use rules::{
    checkpoint_agent_lookup, checkpoint_carry, checkpoint_decode, checkpoint_encoded_field,
    checkpoint_lookup, checkpoint_metadata_plan, checkpoint_snapshot_pair,
    checkpoint_snapshot_projection, checkpoint_update, checkpoint_write_accepted,
    encode_valid_checkpoint, fields as checkpoint_fields, reopened_output,
    validate_read_checkpoint, CheckpointAnchor, CheckpointCarry, CheckpointLookup,
    CheckpointLookupMode, CheckpointUpdate, CheckpointWriteObservation, CheckpointWriteTarget,
    FieldWrite, PublicationKind, SuccessorAnchor,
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

// formal: core — Validate the checkpoint first, then encode and insert the same value. | layer2_core AgentMessageCheckpoint::validate and BSON | The domain function decides the shape. Its refusal and the encoding refusal are returned unchanged. | conversation_checkpoint_storage::rules::encode_valid_checkpoint
pub fn set_field(
    fields: &mut Document,
    value: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    let (field, encoded) =
        encode_valid_checkpoint(value, AgentMessageCheckpoint::validate, |value| {
            record_bson(value).map_err(SandboxStoreError::Corrupt)
        })?;
    fields.insert(field, encoded);
    Ok(())
}

// formal: core — Insert the exact advanced checkpoint, and leave the fields alone without one. | layer2_core AgentMessageCheckpoint::advance and BSON | The domain function chooses the retained anchor. | conversation_checkpoint_storage::rules::checkpoint_carry
pub fn carry_fields(
    row: &Document,
    current: &Agent,
    next: &Agent,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let CheckpointCarry::Write(Some(checkpoint)) =
        checkpoint_carry(read(row)?, |value| value.advance(current, next))
    {
        let (field, encoded) = checkpoint_encoded_field(record_bson(&checkpoint))
            .map_err(SandboxStoreError::Corrupt)?;
        fields.insert(field, encoded);
    }
    Ok(())
}

// formal: core — A missing field is no checkpoint. A present one must decode and pass its validation. | layer2_core AgentMessageCheckpoint::validate and BSON | The domain function decides the shape, and its refusal is returned unchanged. | conversation_checkpoint_storage::rules::validate_read_checkpoint
pub fn read(row: &Document) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    let decoded = row
        .get(FIELD)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson::<AgentMessageCheckpoint>);
    let checkpoint =
        checkpoint_decode(decoded).map_err(|error| SandboxStoreError::Corrupt(error.into()))?;
    validate_read_checkpoint(checkpoint, AgentMessageCheckpoint::validate)
}

/// Only output that carries into the verified successor can pin its attachment.
// formal: core — Return the output only when the advanced checkpoint has exactly the anchor of the successor. | layer2_core AgentMessageCheckpoint::advance | The domain function chooses the retained anchor, and the rule compares that anchor before the output is used. | conversation_checkpoint_storage::rules::reopened_output
pub fn reopened_stream(
    row: &Document,
    current: &Agent,
    next: &Agent,
    target_generation: u64,
) -> Result<Option<String>, SandboxStoreError> {
    let CheckpointCarry::Write(Some(checkpoint)) =
        checkpoint_carry(read(row)?, |value| value.advance(current, next))
    else {
        return Ok(None);
    };
    Ok(reopened_output(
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
        checkpoint.output,
    )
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

// formal: core — Execute the checkpoint carry plan with the original advancement and guarded writer. | conversation_checkpoint_storage::rules::checkpoint_carry
pub async fn carry_checkpoint_with<C, E, Write>(
    stored: Option<C>,
    advance: impl FnOnce(C) -> Option<C>,
    write: impl FnOnce(Option<C>) -> Write,
) -> Result<(), E>
where
    Write: Future<Output = Result<(), E>>,
{
    match checkpoint_carry(stored, advance) {
        CheckpointCarry::Skip => Ok(()),
        CheckpointCarry::Write(checkpoint) => write(checkpoint).await,
    }
}

impl CoreStore {
    // formal: core — Read the snapshot row and return only its optional checkpoint. | conversation_checkpoint_storage::rules::checkpoint_snapshot_projection
    pub async fn load_message_checkpoint(
        &self,
        id: &AgentId,
        decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    ) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
        let snapshot = self.load_message_snapshot(id, decode_agent).await;
        checkpoint_snapshot_projection(snapshot.map(|row| row.map(|snapshot| snapshot.checkpoint)))
    }

    // formal: core — Read one Agent row and decode the Agent before its checkpoint. | conversation_checkpoint_storage::rules::checkpoint_snapshot_pair
    pub async fn load_message_snapshot(
        &self,
        id: &AgentId,
        decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    ) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
        let row = self
            .agents()
            .find_one(checkpoint_agent_filter(id.as_str()))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        match checkpoint_lookup(CheckpointLookupMode::ReadSnapshot, row.as_ref()) {
            CheckpointLookup::UseRow(row) => {
                let (agent, checkpoint) = checkpoint_snapshot_pair(row, decode_agent, read)?;
                Ok(Some(layer2_core::sandbox::store::AgentMessageSnapshot {
                    agent,
                    checkpoint,
                }))
            }
            CheckpointLookup::Absent | CheckpointLookup::MissingWriteTarget => Ok(None),
        }
    }

    // formal: core — Write exactly what the advance returns for a stored checkpoint, and nothing without one. | layer2_core AgentMessageCheckpoint::advance | The domain function chooses the retained anchor. | conversation_checkpoint_storage::rules::checkpoint_carry
    pub async fn carry_message_checkpoint(
        &self,
        row: &Document,
        current: &Agent,
        next: &Agent,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        carry_checkpoint_with(
            read(row).map_err(CheckpointWriteError::Domain)?,
            |checkpoint| checkpoint.advance(current, next),
            |carried| async move {
                self.write_message_checkpoint(next, carried.as_ref(), session, port)
                    .await
            },
        )
        .await
    }

    // formal: core — Read the exact Agent row in the caller's session and write its checkpoint. A missing row is refused. | conversation_checkpoint_storage::rules::checkpoint_lookup
    pub async fn write_message_checkpoint(
        &self,
        current: &Agent,
        checkpoint: Option<&AgentMessageCheckpoint>,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        let row = self
            .agents()
            .find_one(checkpoint_agent_filter(current.id.as_str()))
            .session(&mut *session)
            .await
            .map_err(CheckpointWriteError::Driver)?;
        match checkpoint_lookup(CheckpointLookupMode::WriteGuarded, row) {
            CheckpointLookup::UseRow(row) => {
                self.write_message_checkpoint_from_row(current, &row, checkpoint, session, port)
                    .await
            }
            CheckpointLookup::Absent | CheckpointLookup::MissingWriteTarget => {
                Err(CheckpointWriteError::Domain(SandboxStoreError::NotFound))
            }
        }
    }

    /// Only use a row read in this transaction whose aggregate has not been mutated.
    /// Publication may change the format/head as well as revision and last_seq.
    // formal: core — Encode the planned install or clear and send it through the fenced metadata write. | conversation_checkpoint_storage::rules::checkpoint_update
    pub async fn write_message_checkpoint_from_row(
        &self,
        current: &Agent,
        row: &Document,
        checkpoint: Option<&AgentMessageCheckpoint>,
        session: &mut ClientSession,
        port: &impl CheckpointWritePort,
    ) -> Result<(), CheckpointWriteError> {
        let update = match checkpoint_update(checkpoint) {
            CheckpointUpdate::Install {
                operator,
                checkpoint,
            } => {
                let mut fields = Document::new();
                Publication::Live(checkpoint)
                    .install(row, &mut fields, |row, id| port.lease_record(row, id))
                    .map_err(CheckpointWriteError::Domain)?;
                doc! { operator: fields }
            }
            CheckpointUpdate::Clear {
                operator,
                fields,
                value,
            } => {
                let unset = Document::from_iter(
                    fields.map(|field| (field.to_owned(), Bson::String(value.to_owned()))),
                );
                doc! { operator: unset }
            }
        };
        self.write_message_checkpoint_metadata(current, row, update, session, port)
            .await
    }

    // formal: core — Write with the planned fence and accept only the result that checkpoint_write_accepted allows. | conversation_checkpoint_storage::rules::checkpoint_metadata_plan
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
        let sequence = signed(current.conversation.last_seq, "checkpoint sequence")
            .map_err(|error| CheckpointWriteError::Domain(SandboxStoreError::Corrupt(error)))?;
        let operators: Vec<_> = update.keys().map(String::as_str).collect();
        let plan = checkpoint_metadata_plan(
            sequence,
            current.conversation.runtime_generation,
            &operators,
        );
        filter.insert(plan.sequence_field, plan.sequence);
        filter.insert(
            plan.history_seal_field,
            doc! {"$exists":plan.history_seal_exists},
        );
        let observed = match plan.target {
            CheckpointWriteTarget::Attached(generation) => CheckpointWriteObservation::Guarded(
                port.write_guarded(current, generation, filter, update, session)
                    .await?,
            ),
            CheckpointWriteTarget::DetachedClear {
                null_generation_field,
            } => {
                filter.insert(null_generation_field, Bson::Null);
                let result = self
                    .agents()
                    .update_one(filter, update)
                    .session(session)
                    .await
                    .map_err(CheckpointWriteError::Write)?;
                CheckpointWriteObservation::Detached(result.matched_count)
            }
            CheckpointWriteTarget::Conflict => {
                return Err(CheckpointWriteError::Domain(SandboxStoreError::Conflict));
            }
        };
        if checkpoint_write_accepted(observed) {
            Ok(())
        } else {
            Err(CheckpointWriteError::Domain(SandboxStoreError::Conflict))
        }
    }
}

// formal: core — Encode only the exact requested Agent lookup. | conversation_checkpoint_storage::rules::checkpoint_agent_lookup
pub fn checkpoint_agent_filter(agent_id: &str) -> Document {
    let plan = checkpoint_agent_lookup(agent_id);
    doc! { (plan.field): plan.id }
}
