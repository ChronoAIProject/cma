use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_receipts_spec.rs");

use super::*;
pub use cma_resource_execution_protocol::{EffectJournalV1, RevocationKeyV1};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum StopReason {
    ShareRevoked,
    CapabilityNarrowed,
    ContinuationExpired,
    Recovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BarrierRequestV1 {
    pub protocol: u32,
    pub revocation: RevocationKeyV1,
    pub member: MemberKey,
    pub registration: Digest,
    pub reason: StopReason,
}

impl BarrierRequestV1 {
    // Rule — Refuse an unsupported protocol before checking member audience.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == barrier_admission_rule(self)))]
    pub fn validate(&self) -> ProtocolResult<()> {
        input_checks::validate_barrier_request(
            self.protocol,
            PROTOCOL_VERSION,
            matches!(self.member, MemberKey::Execution { .. }),
            matches!(self.member.receiver().kind, ReceiverKind::Runtime),
            ProtocolError::Unsupported,
            ProtocolError::AudienceMismatch,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BarrierReceiptV1 {
    pub protocol: u32,
    pub request: BarrierRequestV1,
    pub barrier_sequence: Generation,
    pub durable_watermark: Generation,
}

impl BarrierReceiptV1 {
    // formal: blocked — Refuse the version, then validate the request, then require exact request and watermark equality. | ordered validation | Full request equality and upstream refusals are unproved.
    pub fn validate_for(&self, request: &BarrierRequestV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        request.validate()?;
        if &self.request != request || self.durable_watermark != request.revocation.watermark {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum NativeStartState {
    Entered,
    RejectedBeforeStart,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct QuiescenceV1 {
    pub queues_purged: bool,
    pub descendants_absent: bool,
    pub output_closed: bool,
    pub submitters_closed: bool,
    pub pending_local_effects_settled: bool,
    pub local_changes_digest: Digest,
    pub effects: EffectJournalV1,
}

impl QuiescenceV1 {
    // formal: blocked — Validate the effect journal first, then require all five finality observations. | ordered validation | Cross-crate journal validation and Boolean composition are unproved.
    pub fn validate(&self) -> ProtocolResult<()> {
        self.effects.validate()?;
        if !self.queues_purged
            || !self.descendants_absent
            || !self.output_closed
            || !self.submitters_closed
            || !self.pending_local_effects_settled
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum StopEvidenceKind {
    RejectedBeforeStart,
    CooperativeQuiescence,
    TargetedTermination,
}

/// A durable receiver observation, never a submission or continuation permit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct StopReceiptV1 {
    pub protocol: u32,
    pub barrier: BarrierReceiptV1,
    pub stop_sequence: Generation,
    pub evidence: StopEvidenceKind,
    pub quiescence: QuiescenceV1,
}

impl StopReceiptV1 {
    // formal: blocked — Check version and barrier before execution membership and later stop sequence, then require valid quiescence. | ordered validation | Full barrier equality, sequence and effect-finality composition are unproved.
    pub fn validate_for(&self, request: &BarrierRequestV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.barrier.validate_for(request)?;
        if !matches!(request.member, MemberKey::Execution { .. })
            || self.stop_sequence <= self.barrier.barrier_sequence
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        self.quiescence.validate()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReleaseReceiptV1 {
    pub protocol: u32,
    pub barrier: BarrierReceiptV1,
    pub close_sequence: Generation,
    pub producers_closed: bool,
    pub pending_chunks_discarded: bool,
    pub transport_drained: bool,
    pub released_bytes: u64,
}

impl ReleaseReceiptV1 {
    // formal: blocked — Check version and barrier before release membership, later close sequence and all drain evidence. | ordered validation | Barrier and drain-finality composition are unproved.
    pub fn validate_for(&self, request: &BarrierRequestV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.barrier.validate_for(request)?;
        if !matches!(request.member, MemberKey::Release { .. })
            || self.close_sequence <= self.barrier.barrier_sequence
            || !self.producers_closed
            || !self.pending_chunks_discarded
            || !self.transport_drained
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum EffectOperationClass {
    ModelRequest,
    ToolRequest,
    RepositoryRequest,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum EffectOutcome {
    Prepared,
    SubmissionUnknown,
    Submitted,
    CommitConfirmed,
    Rejected,
    ReconciliationRequired,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReleasePermitV1 {
    pub protocol: u32,
    pub release: ReleaseKey,
    pub basis: ExecutionBasisV1,
    pub registration: Digest,
    pub challenge: ReceiverChallengeV1,
    pub sequence: Generation,
}

impl ReleasePermitV1 {
    // formal: blocked — Check version, authority basis, challenge and member before matching audience and permitted read capability. | ordered validation | Cross-crate validation and refusal priority are unproved.
    pub fn validate(&self) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.basis.validate()?;
        self.challenge.validate()?;
        MemberKey::Release {
            release: self.release.clone(),
        }
        .validate()?;
        if self.release.receiver != self.challenge.receiver
            || !matches!(
                self.basis.capability(),
                ProtectedCapability::ReadDetails
                    | ProtectedCapability::ReadHistory
                    | ProtectedCapability::ReadArtifacts
                    | ProtectedCapability::ReadFiles
            )
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }

    // formal: blocked — Validate both permits before exact identity, immediate successor and later window checks. | ordered validation | Dependency calls and exact error priority, including successor overflow, are unproved.
    pub fn validate_after(&self, previous: &Self) -> ProtocolResult<()> {
        self.validate()?;
        previous.validate()?;
        if self.release != previous.release
            || self.basis != previous.basis
            || self.registration != previous.registration
            || self.sequence != previous.sequence.successor()?
            || self.challenge.nonce == previous.challenge.nonce
            || self.challenge.created_tick_ms <= previous.challenge.created_tick_ms
            || self.challenge.deadline_tick_ms <= previous.challenge.deadline_tick_ms
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}
