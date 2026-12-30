//! Apply bounded publication positions to the retained head.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentStatus};

use super::publication_admission::AdmissionKind;

pub use crate::agent_log_reader_rules::{
    choose_rollover, fits_capacity, rollover_source_matches, RolloverDecision, RolloverFacts,
    RolloverPermission, SourceFormat,
};
use crate::{
    agent_log_reader_rules::{
        advance_publication_position, classify_preparation_admission, preparation_append_matches,
        preparation_lineage_matches, preparation_recovery_allowed, publication_seal_successor,
        PreparationAdmission, PreparationGrant, PublicationHeadValues, PublicationLineage,
        PublicationPositionDecision,
    },
    agent_log_segments::{corrupt, digest, Head, Seal, MAX_SEQUENCE},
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
