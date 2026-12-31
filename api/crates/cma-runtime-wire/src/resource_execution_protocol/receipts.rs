use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_receipts_spec.rs");

use super::*;
pub use cma_resource_execution_protocol::{EffectJournalV1, RevocationKeyV1};
mod evidence;

pub use evidence::same_barrier_request;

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
    // Rule — Refuse the version, then validate the request, then require exact request and watermark equality.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == barrier_receipt_rule(self, request)))]
    pub fn validate_for(&self, request: &BarrierRequestV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        request.validate()?;
        if !evidence::same_barrier_request(&self.request, request)
            || self.durable_watermark.get() != request.revocation.watermark.get()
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
    // Rule — Validate the effect journal first, then require all five finality observations.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == quiescence_rule(self)))]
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
    // Rule — Check version and barrier before execution membership and a later stop sequence, then require valid quiescence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == stop_receipt_rule(self, request)))]
    pub fn validate_for(&self, request: &BarrierRequestV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.barrier.validate_for(request)?;
        if !matches!(request.member, MemberKey::Execution { .. })
            || self.stop_sequence.get() <= self.barrier.barrier_sequence.get()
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
    // Rule — Check version and barrier before release membership, a later close sequence and all drain evidence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_receipt_rule(self, request)))]
    pub fn validate_for(&self, request: &BarrierRequestV1) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.barrier.validate_for(request)?;
        if !matches!(request.member, MemberKey::Release { .. })
            || self.close_sequence.get() <= self.barrier.barrier_sequence.get()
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
    // Rule — Check version, authority basis, challenge and member before matching audience and permitted read capability.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_permit_rule(self)))]
    pub fn validate(&self) -> ProtocolResult<()> {
        version(self.protocol)?;
        self.basis.validate()?;
        self.challenge.validate()?;
        input_checks::validate_member_audience(
            false,
            matches!(self.release.receiver.kind, ReceiverKind::Runtime),
            ProtocolError::AudienceMismatch,
        )?;
        if !self
            .release
            .receiver
            .same_receiver(&self.challenge.receiver)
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

    // Rule — Validate both permits before exact identity, immediate successor and later window checks.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires generation_in_domain(previous.sequence),
        ensures result == release_successor_rule(self, previous),
    ))]
    pub fn validate_after(&self, previous: &Self) -> ProtocolResult<()> {
        self.validate()?;
        previous.validate()?;
        if !evidence::same_release(&self.release, &previous.release)
            || !evidence::same_execution_basis(&self.basis, &previous.basis)
            || self.registration.as_str() != previous.registration.as_str()
            || self.sequence.get() != previous.sequence.successor()?.get()
            || self.challenge.nonce.as_str() == previous.challenge.nonce.as_str()
            || self.challenge.created_tick_ms <= previous.challenge.created_tick_ms
            || self.challenge.deadline_tick_ms <= previous.challenge.deadline_tick_ms
        {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for StopReason { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for StopReason { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BarrierRequestV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BarrierRequestV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BarrierReceiptV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BarrierReceiptV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for NativeStartState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for NativeStartState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for QuiescenceV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for QuiescenceV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for StopEvidenceKind { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for StopEvidenceKind { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for StopReceiptV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for StopReceiptV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReleaseReceiptV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReleaseReceiptV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for EffectOperationClass { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for EffectOperationClass { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for EffectOutcome { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for EffectOutcome { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReleasePermitV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReleasePermitV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
