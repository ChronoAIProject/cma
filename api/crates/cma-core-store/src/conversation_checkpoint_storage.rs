//! Store and validate the retained private output checkpoint.

use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, SandboxStoreError},
    Agent,
};
use mongodb::bson::Document;

pub mod rules;

use crate::conversation_checkpoint_replay::checkpoint_lease_record;
use rules::{FieldWrite, PublicationKind};

pub const FIELD: &str = "agent_message_checkpoint";
pub use crate::conversation_checkpoint_replay::LEASE_FIELD;

#[derive(Clone, Copy)]
pub enum Publication<'a> {
    Live(&'a AgentMessageCheckpoint),
    Settlement(&'a AgentMessageCheckpoint),
}

impl Publication<'_> {
    // formal: core — Encode the planned fields while preserving insertion and validation order. | conversation_checkpoint_storage::rules::fields
    pub fn install(self, row: &Document, fields: &mut Document) -> Result<(), SandboxStoreError> {
        let (kind, value) = match self {
            Self::Live(value) => (PublicationKind::Live, value),
            Self::Settlement(value) => (PublicationKind::Settlement, value),
        };
        let (lease, checkpoint) = rules::fields(kind);
        for write in lease.into_iter().chain([checkpoint]) {
            match write {
                FieldWrite::Lease => {
                    fields.insert(LEASE_FIELD, checkpoint_lease_record(row, &value.update_id));
                }
                FieldWrite::Checkpoint => set_field(fields, value)?,
            }
        }
        Ok(())
    }
}

// formal: blocked — cma_kit_mongo::record_bson serializes the validated domain checkpoint.
pub fn set_field(
    fields: &mut Document,
    value: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    value.validate()?;
    let encoded = record_bson(value).map_err(SandboxStoreError::Corrupt)?;
    fields.insert(FIELD, encoded);
    Ok(())
}

// formal: blocked — layer2_core::AgentMessageCheckpoint::advance and MongoDB BSON carry the validated checkpoint unchanged.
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

// formal: blocked — mongodb::bson::deserialize_from_bson decodes and validates the retained checkpoint.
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
// formal: core — Reuse only the validated stream in the exact reopened generation. | conversation_checkpoint_storage::rules::may_reopen
pub fn reopened_stream(
    row: &Document,
    current: &Agent,
    next: &Agent,
    target_generation: u64,
) -> Result<Option<String>, SandboxStoreError> {
    Ok(read(row)?
        .and_then(|checkpoint| checkpoint.advance(current, next))
        .filter(|checkpoint| {
            rules::may_reopen(
                checkpoint.runtime_generation,
                target_generation,
                checkpoint.runtime_generation == target_generation && checkpoint.matches(next),
            )
        })
        .and_then(|checkpoint| checkpoint.output)
        .map(|output| output.stream_id))
}
