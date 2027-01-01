#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationKind {
    Live,
    Settlement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FieldWrite {
    Lease,
    Checkpoint,
}

// Rule — Live publication records the lease before the checkpoint. Settlement writes only the checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_checkpoint_fields_rule(kind, result)))]
pub fn fields(kind: PublicationKind) -> (Option<FieldWrite>, FieldWrite) {
    let lease = match kind {
        PublicationKind::Live => Some(FieldWrite::Lease),
        PublicationKind::Settlement => None,
    };
    (lease, FieldWrite::Checkpoint)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckpointAnchor<'a> {
    pub conversation: &'a str,
    pub generation: u64,
    pub turn: Option<u64>,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SuccessorAnchor<'a> {
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub turn: Option<u64>,
    pub sequence: u64,
}

// Rule — An attachment may use only the exact retained checkpoint for its reopened successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopened_stream_rule(checkpoint, successor, target, result)))]
pub fn may_reopen(
    checkpoint: CheckpointAnchor<'_>,
    successor: SuccessorAnchor<'_>,
    target: u64,
) -> bool {
    matches!(successor.conversation, Some(conversation) if conversation == checkpoint.conversation)
        && checkpoint.generation == target
        && successor.generation == Some(checkpoint.generation)
        && successor.turn == checkpoint.turn
        && successor.sequence == checkpoint.sequence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointWriteTarget {
    Attached(u64),
    DetachedClear { null_generation_field: &'static str },
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointMetadataPlan {
    pub sequence_field: &'static str,
    pub sequence: i64,
    pub history_seal_field: &'static str,
    pub history_seal_exists: bool,
    pub target: CheckpointWriteTarget,
}

// Rule — Fence every metadata write by sequence and absence of a history seal.
// With no attached runtime, only an actual unset operation can clear the checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_metadata_rule(sequence, generation, operators@, result)))]
pub fn checkpoint_metadata_plan(
    sequence: i64,
    generation: Option<u64>,
    operators: &[&str],
) -> CheckpointMetadataPlan {
    let target = if let Some(generation) = generation {
        CheckpointWriteTarget::Attached(generation)
    } else {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index <= operators.len(),
                forall|i: int| 0 <= i < index ==> (#[trigger] operators@[i])@ != "$unset"@,
            decreases operators.len() - index
        ))]
        while index < operators.len() && operators[index] != "$unset" {
            index += 1;
        }
        if index < operators.len() {
            CheckpointWriteTarget::DetachedClear {
                null_generation_field: "record.conversation.runtime_generation",
            }
        } else {
            CheckpointWriteTarget::Conflict
        }
    };
    CheckpointMetadataPlan {
        sequence_field: "record.conversation.last_seq",
        sequence,
        history_seal_field: "channel_history_seal",
        history_seal_exists: false,
        target,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointWriteObservation {
    Guarded(bool),
    Detached(u64),
}

// Rule — A guarded write must apply and a detached write must match exactly one record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_write_observation_rule(observation, result)))]
pub fn checkpoint_write_accepted(observation: CheckpointWriteObservation) -> bool {
    match observation {
        CheckpointWriteObservation::Guarded(applied) => applied,
        CheckpointWriteObservation::Detached(matched) => matched == 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FIELD: &str = "agent_message_checkpoint";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEASE_FIELD: &str = "agent_message_checkpoint_lease";

// Rule — A present field must decode successfully, even when its BSON value is null.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_decode_rule(field, result)))]
pub fn checkpoint_decode<T, E>(field: Option<Result<T, E>>) -> Result<Option<T>, &'static str> {
    match field {
        None => Ok(None),
        Some(Ok(checkpoint)) => Ok(Some(checkpoint)),
        Some(Err(_)) => Err("invalid agent message checkpoint"),
    }
}

// Rule — Install the original encoded value under the checkpoint field after encoding succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_encoded_field_rule(encoded, result)))]
pub fn checkpoint_encoded_field<T, E>(encoded: Result<T, E>) -> Result<(&'static str, T), E> {
    match encoded {
        Ok(value) => Ok((FIELD, value)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointCarry<C> {
    Skip,
    Write(Option<C>),
}

// Rule — Advance only the retained checkpoint. The resulting write uses its exact successor, including a clear.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    requires stored matches Some(checkpoint) ==> advance.requires((checkpoint,)),
        checkpoint_advance_answers_once(stored, advance),
    ensures checkpoint_carry_rule(stored, advance, plan)
))]
pub fn checkpoint_carry<C>(
    stored: Option<C>,
    advance: impl FnOnce(C) -> Option<C>,
) -> CheckpointCarry<C> {
    match stored {
        None => CheckpointCarry::Skip,
        Some(checkpoint) => CheckpointCarry::Write(advance(checkpoint)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointUpdate<C> {
    Install {
        operator: &'static str,
        checkpoint: C,
    },
    Clear {
        operator: &'static str,
        fields: [&'static str; 2],
        value: &'static str,
    },
}

// Rule — Set the original checkpoint or unset both checkpoint fields in their stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_update_rule(checkpoint, result)))]
pub fn checkpoint_update<C>(checkpoint: Option<C>) -> CheckpointUpdate<C> {
    match checkpoint {
        Some(checkpoint) => CheckpointUpdate::Install {
            operator: "$set",
            checkpoint,
        },
        None => CheckpointUpdate::Clear {
            operator: "$unset",
            fields: [FIELD, LEASE_FIELD],
            value: "",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointAgentLookup<'a> {
    pub field: &'static str,
    pub id: &'a str,
}

// Rule — Both checkpoint reads and writes select the exact Agent ID supplied by the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures checkpoint_agent_lookup_rule(id, plan)))]
pub fn checkpoint_agent_lookup(id: &str) -> CheckpointAgentLookup<'_> {
    CheckpointAgentLookup { field: "_id", id }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointLookupMode {
    ReadSnapshot,
    WriteGuarded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointLookup<Row> {
    UseRow(Row),
    Absent,
    MissingWriteTarget,
}

// Rule — A missing read is optional, while a guarded write requires the exact observed row.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures checkpoint_lookup_rule(mode, row, plan)))]
pub fn checkpoint_lookup<Row>(
    mode: CheckpointLookupMode,
    row: Option<Row>,
) -> CheckpointLookup<Row> {
    match (mode, row) {
        (_, Some(row)) => CheckpointLookup::UseRow(row),
        (CheckpointLookupMode::ReadSnapshot, None) => CheckpointLookup::Absent,
        (CheckpointLookupMode::WriteGuarded, None) => CheckpointLookup::MissingWriteTarget,
    }
}

// Rule — Decode the exact same row twice, preserving Agent refusal before checkpoint decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires decode_agent.requires((row,)),
        forall |agent: A| #[trigger] decode_agent.ensures((row,), Ok(agent)) ==> decode_checkpoint.requires((row,)),
        snapshot_pair_answers_once(row, decode_agent, decode_checkpoint),
    ensures checkpoint_snapshot_pair_rule(row, decode_agent, decode_checkpoint, result)
))]
pub fn checkpoint_snapshot_pair<'a, Row, A, C, E>(
    row: &'a Row,
    decode_agent: impl FnOnce(&'a Row) -> Result<A, E>,
    decode_checkpoint: impl FnOnce(&'a Row) -> Result<Option<C>, E>,
) -> Result<(A, Option<C>), E> {
    let agent = decode_agent(row)?;
    let checkpoint = decode_checkpoint(row)?;
    Ok((agent, checkpoint))
}

// Rule — A checkpoint-only read retains the optional field and the original snapshot refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_snapshot_projection_rule(snapshot, result)))]
pub fn checkpoint_snapshot_projection<C, E>(
    snapshot: Result<Option<Option<C>>, E>,
) -> Result<Option<C>, E> {
    match snapshot {
        Ok(Some(checkpoint)) => Ok(checkpoint),
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    }
}

// Rule — Only a checkpoint anchored to the requested successor may supply its original output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopened_output_rule(checkpoint, successor, target, output, result)))]
pub fn reopened_output<T>(
    checkpoint: CheckpointAnchor<'_>,
    successor: SuccessorAnchor<'_>,
    target: u64,
    output: Option<T>,
) -> Option<T> {
    if may_reopen(checkpoint, successor, target) {
        output
    } else {
        None
    }
}

// Rule — Validate only a present checkpoint and preserve both the original value and the exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires checkpoint matches Some(value) ==> validate.requires((&value,)),
        read_validation_answers_once(checkpoint, validate),
    ensures checkpoint_read_validation_rule(checkpoint, validate, result)
))]
pub fn validate_read_checkpoint<T, E>(
    checkpoint: Option<T>,
    validate: impl FnOnce(&T) -> Result<(), E>,
) -> Result<Option<T>, E> {
    if let Some(value) = &checkpoint {
        validate(value)?;
    }
    Ok(checkpoint)
}

// Rule — Only the original checkpoint can be encoded, and only after its validation succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires validate.requires((checkpoint,)),
        validate.ensures((checkpoint,), Ok(())) ==> encode.requires((checkpoint,)),
        write_encoding_answers_once(checkpoint, validate, encode),
    ensures checkpoint_write_encoding_rule(checkpoint, validate, encode, result)
))]
pub fn encode_valid_checkpoint<'a, T, B, E>(
    checkpoint: &'a T,
    validate: impl FnOnce(&'a T) -> Result<(), E>,
    encode: impl FnOnce(&'a T) -> Result<B, E>,
) -> Result<(&'static str, B), E> {
    validate(checkpoint)?;
    checkpoint_encoded_field(encode(checkpoint))
}
