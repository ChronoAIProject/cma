//! Pure bounded publication planning. The caller supplies the active source
//! proof and persists this plan with its existing aggregate/lease transaction.
use layer2_core::sandbox::{
    store::{SandboxStoreError, MAX_AGENT_LOG_BATCH_SIZE, NORMAL_AGENT_LOG_ENTRIES},
    AgentLogEntry, AgentLogKind,
};
use mongodb::bson::{self, Binary, RawDocumentBuf};

use super::{corrupt, digest, Head, Seal, MAX_BYTES, MAX_SEAL_BYTES, MAX_SEQUENCE};
#[cfg(test)]
use crate::agent_log_codec::log_document;
use crate::agent_log_codec::turn_log_document;

use super::{DELETE_RESERVE_BYTES, NORMAL_AGENT_LOG_BYTES, STOP_RESERVE_BYTES};

pub mod batch;
pub mod capacity;
pub mod encoding;
pub mod head;
pub mod link;
pub mod preflight;
pub mod rollover;
pub mod seal_fields;
pub use capacity::AppendCapacity;
#[cfg(test)]
use encoding::DOCUMENT_BYTES;
use head::{HeadCoordinates, HeadRefusal};
use preflight::{PreflightRefusal, PublicationBinding};
use rollover::{RolloverAction, RolloverRefusal};
pub use rollover::{RolloverPermission, SourceFormat};
use seal_fields::SealHead;

const NORMAL_COUNT: i64 = 10_000;
const NORMAL_BYTES: i64 = 64 * 1024 * 1024;
const STOP_COUNT: i64 = NORMAL_COUNT + 64;
const STOP_BYTES: i64 = NORMAL_BYTES + STOP_RESERVE_BYTES as i64;
pub const STOP_RESERVE_ENTRIES: u64 = 64;
pub const DELETE_RESERVE_ENTRIES: u64 = 64;
pub const STOP_AGENT_LOG_ENTRIES: u64 = NORMAL_AGENT_LOG_ENTRIES + STOP_RESERVE_ENTRIES;
pub const PHYSICAL_AGENT_LOG_ENTRIES: u64 = STOP_AGENT_LOG_ENTRIES + DELETE_RESERVE_ENTRIES;
const STOP_AGENT_LOG_BYTES: usize = NORMAL_AGENT_LOG_BYTES + STOP_RESERVE_BYTES;
const PHYSICAL_AGENT_LOG_BYTES: usize = STOP_AGENT_LOG_BYTES + DELETE_RESERVE_BYTES;

// Keep the verified publication budgets in lockstep with the stored format and domain limits.
const _: () = {
    assert!(rollover::MAX_APPEND_BATCH == MAX_AGENT_LOG_BATCH_SIZE);
    assert!(encoding::MAX_ENCODED_SEQUENCE == MAX_SEQUENCE);
    assert!(seal_fields::SERIALIZED_SEAL_MAX == MAX_SEAL_BYTES);
    assert!(
        capacity::NORMAL.0 == NORMAL_AGENT_LOG_ENTRIES && capacity::NORMAL.0 as i64 == NORMAL_COUNT
    );
    assert!(
        capacity::NORMAL.1 == NORMAL_AGENT_LOG_BYTES && capacity::NORMAL.1 as i64 == NORMAL_BYTES
    );
    assert!(capacity::STOP.0 == STOP_AGENT_LOG_ENTRIES && capacity::STOP.0 as i64 == STOP_COUNT);
    assert!(capacity::STOP.1 == STOP_AGENT_LOG_BYTES && capacity::STOP.1 as i64 == STOP_BYTES);
    assert!(
        capacity::DELETE.0 == PHYSICAL_AGENT_LOG_ENTRIES
            && capacity::DELETE.0 as i64 == super::MAX_ENTRIES
    );
    assert!(
        capacity::DELETE.1 == PHYSICAL_AGENT_LOG_BYTES && capacity::DELETE.1 as i64 == MAX_BYTES
    );
};

// formal: core — Enforce the inclusive publication batch bound. | Tracing and domain error | Log the original count and limit on refusal. | agent_log_segments::writer_plan::rollover::append_batch_size_valid
pub fn ensure_append_batch_size(pending: usize) -> Result<(), SandboxStoreError> {
    if rollover::append_batch_size_allowed(pending) {
        Ok(())
    } else {
        tracing::warn!(
            limit_kind = "batch_entries",
            pending_entries = pending,
            max_entries = MAX_AGENT_LOG_BATCH_SIZE,
            "Agent log capacity rejected"
        );
        Err(capacity_error())
    }
}

pub struct EncodedBatch {
    rows: Vec<RawDocumentBuf>,
    row_count: i64,
    encoded_bytes: i64,
    agent_id: String,
    incarnation: String,
    expected_seq: i64,
}

impl EncodedBatch {
    /// Encode exactly the documents that will be inserted, including query
    /// fields and IDs. Never estimate JSON text or rewrite retained source BSON.
    // formal: core — Encode a bounded contiguous publication batch. | BSON serialization and construction | Borrow the original entry in source order, carry its turn state, and apply the checked row step. | writer_plan::batch::writer_batch_step_rule
    pub fn for_turn(
        head: &Head,
        entries: &[AgentLogEntry],
        mut active_turn: Option<u64>,
    ) -> Result<Self, SandboxStoreError> {
        ensure_append_batch_size(entries.len())?;
        let binding = PublicationBinding {
            agent: head.agent_id.as_str(),
            incarnation: head.incarnation.as_str(),
            last_seq: head.last_seq,
        };
        let mut assembly = batch::Assembly {
            rows: Vec::with_capacity(entries.len()),
            encoded_bytes: 0,
        };
        for entry in entries {
            batch::append(
                &mut assembly,
                binding,
                batch::SourceRow {
                    agent: entry.agent_id.as_str(),
                    sequence: entry.seq,
                    created: matches!(entry.kind, AgentLogKind::Created { .. }),
                },
                || {
                    let document = turn_log_document(entry, &mut active_turn)?;
                    bson::serialize_to_vec(&document).map_err(|_| corrupt())
                },
                |bytes| RawDocumentBuf::from_bytes(bytes).map_err(|_| corrupt()),
            )
            .map_err(|refusal| match refusal {
                batch::AssemblyError::RowIdentity => SandboxStoreError::SequenceConflict,
                batch::AssemblyError::Capacity => capacity_error(),
                batch::AssemblyError::Encode(error) => error,
            })?;
        }
        let stamp = batch::stamp(binding, assembly.rows.len(), assembly.encoded_bytes)
            .ok_or_else(capacity_error)?;
        Ok(Self {
            rows: assembly.rows,
            row_count: stamp.row_count,
            encoded_bytes: stamp.encoded_bytes,
            agent_id: stamp.binding.agent.into(),
            incarnation: stamp.binding.incarnation.into(),
            expected_seq: stamp.binding.last_seq,
        })
    }

    // formal: no decision — Borrow the original encoded rows.
    pub fn rows(&self) -> &[RawDocumentBuf] {
        &self.rows
    }

    // formal: no decision — Read the signed row count returned by the batch stamp.
    fn count(&self) -> i64 {
        self.row_count
    }
}

pub struct PublicationPlan {
    pub head: Head,
    pub seal: Option<Seal>,
}

// formal: core — Build the next head and optional seal. | BSON, domain errors and digest | Apply the verified preflight, rollover and successor rules and carry the returned seal into the head link. | agent_log_segments::writer_plan::link::writer_head_link_rule
pub fn plan(
    current: &Head,
    leaves: Binary,
    batch: &EncodedBatch,
    capacity_class: AppendCapacity,
    permission: RolloverPermission,
    source: SourceFormat,
    operation_key: &str,
) -> Result<PublicationPlan, SandboxStoreError> {
    current.validate()?;
    preflight::preflight(
        PublicationBinding {
            agent: current.agent_id.as_str(),
            incarnation: current.incarnation.as_str(),
            last_seq: current.last_seq,
        },
        PublicationBinding {
            agent: batch.agent_id.as_str(),
            incarnation: batch.incarnation.as_str(),
            last_seq: batch.expected_seq,
        },
        operation_key.len(),
        leaves.subtype == mongodb::bson::spec::BinarySubtype::Generic,
        leaves.bytes.len(),
        current.active_count,
    )
    .map_err(|refusal| match refusal {
        PreflightRefusal::SequenceConflict => SandboxStoreError::SequenceConflict,
        PreflightRefusal::Corrupt => corrupt(),
    })?;
    let action = rollover::action(
        source,
        permission,
        current.active_ordinal,
        capacity_class,
        (current.active_count, current.active_bytes),
        (batch.count(), batch.encoded_bytes),
    )
    .map_err(|refusal| match refusal {
        RolloverRefusal::Corrupt => corrupt(),
        RolloverRefusal::Capacity => capacity_error(),
        RolloverRefusal::AdmissionClosed => admission_closed(),
    })?;
    let seal = if matches!(action, RolloverAction::Seal) {
        Some(seal(current, leaves, source, operation_key)?)
    } else {
        None
    };
    let next = head::successor(
        HeadCoordinates {
            active_ordinal: current.active_ordinal,
            active_start_seq: current.active_start_seq,
            revision: current.revision,
            last_seq: current.last_seq,
            active_count: current.active_count,
            active_bytes: current.active_bytes,
            lifetime_bytes: current.lifetime_bytes,
        },
        source,
        &action,
        (batch.count(), batch.encoded_bytes),
    )
    .map_err(|refusal| match refusal {
        HeadRefusal::Corrupt => corrupt(),
        HeadRefusal::SequenceConflict => SandboxStoreError::SequenceConflict,
    })?;
    let mut head = current.clone();
    let link = link::head_link(
        next.last_seq,
        head.previous_seal,
        seal.as_ref().map(|seal| seal.seal_digest.clone()),
    );
    head.previous_seal = link.previous_seal;
    head.active_ordinal = next.active_ordinal;
    head.active_start_seq = next.active_start_seq;
    head.revision = next.revision;
    head.last_seq = next.last_seq;
    head.active_count = next.active_count;
    head.active_bytes = next.active_bytes;
    head.lifetime_count = link.lifetime_count;
    head.lifetime_bytes = next.lifetime_bytes;
    head.projection_through = link.projection_through;
    head.validate()?;
    Ok(PublicationPlan { head, seal })
}

/// Read-only admission hint. Final publication recaptures and validates source.
// formal: core — Determine whether the normal publication needs a rollover. | Encoded BSON batch | Validate and encode the original entries before querying their count and byte size. | agent_log_segments::writer_plan::rollover::normal_rollover_rule
pub fn needs_normal_rollover(
    head: &Head,
    entries: &[AgentLogEntry],
    active_turn: Option<u64>,
) -> Result<bool, SandboxStoreError> {
    head.validate()?;
    let batch = EncodedBatch::for_turn(head, entries, active_turn)?;
    rollover::normal_required(
        (head.active_count, head.active_bytes),
        (batch.count(), batch.encoded_bytes),
    )
    .ok_or_else(capacity)
}

// formal: core — Build the seal for the exact active segment. | BSON, formatting and digest | Render the planned fields and check the original serialized bytes before publication. | agent_log_segments::writer_plan::seal_fields::writer_seal_fields_rule
fn seal(
    head: &Head,
    leaves: Binary,
    source: SourceFormat,
    operation_key: &str,
) -> Result<Seal, SandboxStoreError> {
    let fields = seal_fields::fields(
        SealHead {
            binding: PublicationBinding {
                agent: head.agent_id.as_str(),
                incarnation: head.incarnation.as_str(),
                last_seq: head.last_seq,
            },
            ordinal: head.active_ordinal,
            first: head.active_start_seq,
            entries: head.active_count,
            bytes: head.active_bytes,
            lifetime_entries: head.lifetime_count,
            lifetime_bytes: head.lifetime_bytes,
        },
        source,
        operation_key,
    );
    let mut value = Seal {
        id: Seal::identity(fields.agent, fields.incarnation, fields.ordinal),
        format_version: fields.format_version,
        agent_id: fields.agent.into(),
        incarnation: fields.incarnation.into(),
        ordinal: fields.ordinal,
        start_seq: fields.start_seq,
        end_seq: fields.end_seq,
        entry_count: fields.entry_count,
        encoded_bytes: fields.encoded_bytes,
        previous_seal: head.previous_seal.clone(),
        prefix_count: fields.prefix_count,
        prefix_bytes: fields.prefix_bytes,
        leaf_digests: leaves,
        seal_digest: digest::binary(Vec::new()),
        digest_version: digest::VERSION.into(),
        sealing_operation: fields.operation.into(),
        source_format: fields.source_format.into(),
        storage_kind: fields.storage_kind.into(),
    };
    value.seal_digest = value.digest();
    value.validate()?;
    if !seal_fields::size_allowed(bson::serialize_to_vec(&value).map_err(|_| corrupt())?.len()) {
        return Err(capacity_error());
    }
    Ok(value)
}

// formal: no decision — Return the existing capacity error.
fn capacity_error() -> SandboxStoreError {
    SandboxStoreError::AgentLogCapacityExceeded
}

// formal: no decision — Return the existing gate error.
fn admission_closed() -> SandboxStoreError {
    // A policy change must never select #1342's deterministic capacity-failure
    // settlement. Keep the original pending publication available for recovery.
    SandboxStoreError::Unavailable(
        "Agent log rollover admission is closed; retain the original operation".into(),
    )
}

#[cfg(test)]
#[path = "writer_plan_tests.rs"]
mod tests;
