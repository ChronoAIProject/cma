//! Apply bounded publication positions to the retained head.

use layer2_core::sandbox::{
    store::{SandboxStoreError, MAX_AGENT_LOG_BATCH_SIZE},
    Agent, AgentLogEntry, AgentLogKind, AgentStatus,
};
use mongodb::bson::{self, spec::BinarySubtype, Binary, Document, RawDocumentBuf};

use super::publication_admission::AdmissionKind;

pub use crate::agent_log_reader_rules::{
    choose_rollover, fits_capacity, rollover_source_matches, RolloverDecision, RolloverFacts,
    RolloverPermission, SourceFormat,
};
use crate::{
    agent_log_reader_rules::{
        advance_publication_position, append_batch_size_fits, charge_segment_row,
        classify_normal_rollover, classify_preparation_admission, preparation_append_matches,
        preparation_lineage_matches, preparation_recovery_allowed, publication_batch_matches,
        publication_seal_input_allowed, publication_seal_size_fits, publication_seal_successor,
        segmented_append_sequence, source_row, NormalRolloverDecision, PreparationAdmission,
        PreparationGrant, PublicationHeadValues, PublicationLineage, PublicationPositionDecision,
        SourceRow,
    },
    agent_log_segments::{corrupt, digest, Head, Seal, MAX_BYTES, MAX_SEAL_BYTES, MAX_SEQUENCE},
};

/// Advance the fork only after both successor positions are representable.
// formal: blocked — Apply the verified successor to the retained BSON head and seal. | BSON | agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
pub fn advance_sealed_head(head: &mut Head, seal: &Seal) -> Result<(), SandboxStoreError> {
    (head.active_ordinal, head.active_start_seq) =
        publication_seal_successor(head.active_ordinal, head.last_seq).ok_or_else(corrupt)?;
    head.active_count = 0;
    head.active_bytes = 0;
    head.previous_seal = Some(seal.seal_digest.clone());
    Ok(())
}

/// Publish the exact verified head position after any optional seal.
// formal: blocked — Preserve the BSON head fields and the original error mapping. | BSON | agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
pub fn advance_head(
    head: &mut Head,
    source: SourceFormat,
    batch: (i64, i64),
) -> Result<(), SandboxStoreError> {
    let current = PublicationHeadValues {
        revision: head.revision,
        last_seq: head.last_seq,
        active_count: head.active_count,
        active_bytes: head.active_bytes,
        lifetime_bytes: head.lifetime_bytes,
    };
    let updated = match advance_publication_position(&current, source, batch, MAX_SEQUENCE) {
        PublicationPositionDecision::Corrupt => return Err(corrupt()),
        PublicationPositionDecision::Sequence => return Err(SandboxStoreError::SequenceConflict),
        PublicationPositionDecision::Advance(values) => values,
    };
    head.revision = updated.revision;
    head.last_seq = updated.last_seq;
    head.active_count = updated.active_count;
    head.active_bytes = updated.active_bytes;
    head.lifetime_count = updated.last_seq;
    head.lifetime_bytes = updated.lifetime_bytes;
    head.projection_through = updated.last_seq;
    head.validate()
}

/// Bind the requested append to its captured Agent and immutable lineage.
// formal: blocked — Observe the original Agent fields and its canonical incarnation. | Agent and digest representation | writer_rejects_stale_domain_fence_mismatched_result_and_different_session
pub fn require_preparation_binding(
    current: &Agent,
    next: &Agent,
    captured: &Agent,
    incarnation: &str,
    rows: usize,
) -> Result<(), SandboxStoreError> {
    if current != captured
        || current.id != next.id
        || digest::incarnation(current) != incarnation
        || digest::incarnation(current) != digest::incarnation(next)
        || !preparation_lineage_matches(&lineage(current), &lineage(next))
        || !preparation_append_matches(
            current.revision,
            next.revision,
            current.conversation.last_seq,
            next.conversation.last_seq,
            rows as u64,
        )
    {
        return Err(corrupt());
    }
    Ok(())
}

fn lineage(agent: &Agent) -> PublicationLineage<'_> {
    PublicationLineage {
        fingerprint: &agent.creation_fingerprint,
        creation_worktree: agent.creation_worktree_id().as_str(),
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
    }
}

/// Recovery has no append or conversation/worktree mutation and cannot be ready.
// formal: blocked — Observe the compared Agent values. | Agent and conversation representation | closed_gate_recovers_one_exact_admission_without_admitting_a_new_batch
pub fn recovery_preserves_prepare_input(current: &Agent, next: &Agent, empty: bool) -> bool {
    let same_conversation = empty && next.conversation == current.conversation;
    let same_worktree = same_conversation && next.worktree_id == current.worktree_id;
    preparation_recovery_allowed(
        empty,
        same_conversation,
        same_worktree,
        next.status == AgentStatus::Ready,
    )
}

/// Observe only the kind of the already checked admission row.
// formal: blocked — Translate the persisted admission kind into the verified input. | BSON admission record | real_capture_rollover_requires_finite_admission_and_survives_gate_close
pub fn preparation_admission_for_record(
    source: SourceFormat,
    admission: Option<AdmissionKind>,
    bootstrap: bool,
) -> PreparationAdmission {
    let grant = match admission {
        None => PreparationGrant::None,
        Some(AdmissionKind::Activation) => PreparationGrant::Activation,
        Some(AdmissionKind::Rollover) => PreparationGrant::Rollover,
        Some(AdmissionKind::CapacityRecovery) => PreparationGrant::Recovery,
    };
    classify_preparation_admission(source, grant, bootstrap)
}

/// Refuse oversized append batches before folding or encoding their entries.
// formal: blocked — Record the original capacity warning when the verified count gate refuses. | tracing | agent_log_strand_c::projection_delta_requires_exact_source_and_budget
pub fn ensure_append_batch_size(pending: usize) -> Result<(), SandboxStoreError> {
    if append_batch_size_fits(pending, MAX_AGENT_LOG_BATCH_SIZE) {
        Ok(())
    } else {
        tracing::warn!(
            limit_kind = "batch_entries",
            pending_entries = pending,
            max_entries = MAX_AGENT_LOG_BATCH_SIZE,
            "Agent log capacity rejected"
        );
        Err(capacity())
    }
}

pub const NORMAL_PUBLICATION_COUNT: i64 = 10_000;
pub const NORMAL_PUBLICATION_BYTES: i64 = 64 * 1024 * 1024;

pub struct EncodedBatch {
    rows: Vec<RawDocumentBuf>,
    encoded_bytes: i64,
    agent_id: String,
    incarnation: String,
    expected_seq: i64,
}

impl EncodedBatch {
    /// Materialize the exact BSON buffers the caller will insert in order.
    // formal: blocked — Apply the caller's established turn encoder and verified row and byte bounds to raw BSON. | Agent and BSON | agent_log_strand_c::encoded_publication_batch_checks_sequences_and_normal_rollover
    pub fn encode(
        head: &Head,
        entries: &[AgentLogEntry],
        mut encode_entry: impl FnMut(&AgentLogEntry) -> Result<Document, SandboxStoreError>,
    ) -> Result<Self, SandboxStoreError> {
        ensure_append_batch_size(entries.len())?;
        let mut rows = Vec::with_capacity(entries.len());
        let mut encoded_bytes = 0_i64;
        for (offset, entry) in entries.iter().enumerate() {
            let sequence = segmented_append_sequence(head.last_seq, offset as u64, MAX_SEQUENCE)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            if source_row(
                entry.agent_id.as_str() == head.agent_id,
                i64::try_from(entry.seq).ok(),
                sequence,
                MAX_SEQUENCE,
                matches!(entry.kind, AgentLogKind::Created { .. }),
            ) != SourceRow::Accepted
            {
                return Err(SandboxStoreError::SequenceConflict);
            }
            let document = encode_entry(entry)?;
            let bytes = bson::serialize_to_vec(&document).map_err(|_| corrupt())?;
            encoded_bytes = charge_segment_row(encoded_bytes, bytes.len() as i64, MAX_BYTES)
                .ok_or_else(capacity)?;
            rows.push(RawDocumentBuf::from_bytes(bytes).map_err(|_| corrupt())?);
        }
        Ok(Self {
            rows,
            encoded_bytes,
            agent_id: head.agent_id.clone(),
            incarnation: head.incarnation.clone(),
            expected_seq: head.last_seq,
        })
    }

    // formal: no decision — Borrow the exact encoded buffers for persistence.
    pub fn rows(&self) -> &[RawDocumentBuf] {
        &self.rows
    }

    // formal: blocked — Read the size and identity from the retained BSON buffer container. | Vec and strings | agent_log_strand_c::encoded_publication_batch_checks_sequences_and_normal_rollover
    pub fn binding(&self) -> PublicationBatch<'_> {
        PublicationBatch {
            agent_id: &self.agent_id,
            incarnation: &self.incarnation,
            expected_seq: self.expected_seq,
            count: self.rows.len() as i64,
            encoded_bytes: self.encoded_bytes,
        }
    }
}

/// Compute the pre-admission hint for an already encoded append.
// formal: blocked — Observe the encoded buffers and captured BSON head for the verified normal-capacity rule. | BSON buffering | agent_log_strand_c::encoded_publication_batch_checks_sequences_and_normal_rollover
pub fn normal_rollover_needed(
    head: &Head,
    batch: &EncodedBatch,
) -> Result<bool, SandboxStoreError> {
    let limits = (NORMAL_PUBLICATION_COUNT, NORMAL_PUBLICATION_BYTES);
    let pending = (batch.rows.len() as i64, batch.encoded_bytes);
    match classify_normal_rollover(
        batch.rows.is_empty(),
        fits_capacity((0, 0), pending, limits),
        fits_capacity((head.active_count, head.active_bytes), pending, limits),
    ) {
        NormalRolloverDecision::Capacity => Err(capacity()),
        NormalRolloverDecision::Keep => Ok(false),
        NormalRolloverDecision::Rollover => Ok(true),
    }
}

pub struct PublicationBatch<'a> {
    pub agent_id: &'a str,
    pub incarnation: &'a str,
    pub expected_seq: i64,
    pub count: i64,
    pub encoded_bytes: i64,
}

pub struct PublicationCapacity {
    pub limits: (i64, i64),
    pub terminal: bool,
}

pub struct PublicationPlan {
    pub head: Head,
    pub seal: Option<Seal>,
}

/// Bind the encoded batch to the captured head and plan its optional seal.
/// The caller supplies the existing capacity class limits and terminal flag.
// formal: blocked — Observe BSON format and construct the retained seal and head using the verified input, rollover and progression rules. | BSON head and seal | agent_log_strand_c::publication_plan_rejects_foreign_batches_and_bad_seal_input
pub fn plan_publication(
    current: &Head,
    leaves: Binary,
    batch: PublicationBatch<'_>,
    append_capacity: PublicationCapacity,
    permission: RolloverPermission,
    source: SourceFormat,
    operation_key: &str,
) -> Result<PublicationPlan, SandboxStoreError> {
    current.validate()?;
    if !publication_batch_matches(
        (batch.agent_id, batch.incarnation, batch.expected_seq),
        (&current.agent_id, &current.incarnation, current.last_seq),
    ) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    if !publication_seal_input_allowed(
        operation_key.len(),
        leaves.subtype == BinarySubtype::Generic,
        i64::try_from(leaves.bytes.len()).ok(),
        current.active_count,
    ) || !rollover_source_matches(source, permission, current.active_ordinal)
    {
        return Err(corrupt());
    }
    let active = (current.active_count, current.active_bytes);
    let pending = (batch.count, batch.encoded_bytes);
    let rollover = match choose_rollover(RolloverFacts {
        source,
        permission,
        whole_fits: fits_capacity((0, 0), pending, append_capacity.limits),
        legacy_full: !fits_capacity(
            active,
            (0, 0),
            (NORMAL_PUBLICATION_COUNT - 1, NORMAL_PUBLICATION_BYTES - 1),
        ),
        active_fits: fits_capacity(active, pending, append_capacity.limits),
        batch_empty: batch.count == 0,
        active_empty: current.active_count == 0,
        terminal: append_capacity.terminal,
    }) {
        RolloverDecision::Keep => false,
        RolloverDecision::Seal => true,
        RolloverDecision::Closed => return Err(admission_closed()),
        RolloverDecision::Capacity => return Err(capacity()),
        RolloverDecision::Corrupt => return Err(corrupt()),
    };
    let mut head = current.clone();
    let seal = if rollover {
        let seal = seal(current, leaves, source, operation_key)?;
        advance_sealed_head(&mut head, &seal)?;
        Some(seal)
    } else {
        None
    };
    advance_head(&mut head, source, pending)?;
    Ok(PublicationPlan { head, seal })
}

// formal: blocked — Assemble the persisted BSON seal with the original construction and check its verified size cap. | BSON and digest representation | agent_log_strand_c::publication_plan_rejects_foreign_batches_and_bad_seal_input
fn seal(
    head: &Head,
    leaves: Binary,
    source: SourceFormat,
    operation_key: &str,
) -> Result<Seal, SandboxStoreError> {
    let mut value = Seal {
        id: Seal::identity(&head.agent_id, &head.incarnation, head.active_ordinal),
        format_version: 1,
        agent_id: head.agent_id.clone(),
        incarnation: head.incarnation.clone(),
        ordinal: head.active_ordinal,
        start_seq: head.active_start_seq,
        end_seq: head.last_seq,
        entry_count: head.active_count,
        encoded_bytes: head.active_bytes,
        previous_seal: head.previous_seal.clone(),
        prefix_count: head.lifetime_count,
        prefix_bytes: head.lifetime_bytes,
        leaf_digests: leaves,
        seal_digest: digest::binary(Vec::new()),
        digest_version: digest::VERSION.into(),
        sealing_operation: operation_key.into(),
        source_format: match source {
            SourceFormat::Legacy => "legacy_v1",
            SourceFormat::Segmented => "segmented_v1",
        }
        .into(),
        storage_kind: "mongo".into(),
    };
    value.seal_digest = value.digest();
    value.validate()?;
    let bytes = bson::serialize_to_vec(&value).map_err(|_| corrupt())?;
    if !publication_seal_size_fits(bytes.len(), MAX_SEAL_BYTES) {
        return Err(capacity());
    }
    Ok(value)
}

fn capacity() -> SandboxStoreError {
    SandboxStoreError::AgentLogCapacityExceeded
}

fn admission_closed() -> SandboxStoreError {
    // A policy change must never select #1342's deterministic capacity-failure
    // settlement. Keep the original pending publication available for recovery.
    SandboxStoreError::Unavailable(
        "Agent log rollover admission is closed; retain the original operation".into(),
    )
}
