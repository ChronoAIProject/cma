//! Retained unpublished-recovery evidence and quiescence binding.
use std::collections::BTreeSet;

use cma_types::{seconds_from_rfc3339, AgentId, SandboxId, SandboxProfileId, SubjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::binding::validation::valid_sha256;
use crate::home_recovery_records::SandboxHomeRecovery;
use crate::lease::{ActiveOpLease, MajorOpKind};
use crate::recovery_generation::provider_source_generation;
use crate::rotation_records::SandboxRotationIdentity;
use crate::runtime_binding::RuntimeBinding;
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;
use crate::store::SandboxStoreError;
use crate::SandboxModelError;

/// Borrow the exact current lifecycle values from a Sandbox.
pub struct UnpublishedRecoverySourceView<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub profile_id: &'a SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: &'a str,
    pub operation: Option<&'a ActiveOpLease>,
    pub home: Option<&'a SandboxHomeRecovery>,
    pub runtime: Option<&'a RuntimeBinding>,
    pub suspended_runtime: Option<&'a RuntimeBinding>,
    pub reservation: Option<&'a SandboxRuntimeProvisionReservation>,
    pub generation_high_water: u64,
}

pub trait UnpublishedRecoverySource {
    fn unpublished_recovery_source(&self) -> UnpublishedRecoverySourceView<'_>;
}

/// Delegate live admission checks to the complete, transaction-owned snapshot.
pub trait UnpublishedRecoveryAdmission {
    fn validate_unpublished_proof(
        &self,
        proof: &SandboxUnpublishedRecoveryProof,
    ) -> Result<(), SandboxStoreError>;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRecoveryConversationProof {
    pub agent_id: AgentId,
    pub conversation_id: String,
    /// Digest of the exact original conversation history observed by the provider.
    pub history_sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "SandboxRecoveryConversationProof",
    rename = "SandboxRecoveryConversationProof",
    deny_unknown_fields
)]
struct SandboxRecoveryConversationProofWire {
    agent_id: AgentId,
    conversation_id: String,
    /// Digest of the exact original conversation history observed by the provider.
    history_sha256: String,
}

impl Serialize for SandboxRecoveryConversationProof {
    // formal: no decision — Write the existing retained fields through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SandboxRecoveryConversationProofWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for SandboxRecoveryConversationProof {
    // formal: no decision — Read the existing retained fields through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SandboxRecoveryConversationProofWire::deserialize(deserializer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxUnpublishedRecoveryProof {
    pub sandbox_id: SandboxId,
    pub runtime_id: String,
    pub runtime_generation: u64,
    /// Exact uncompleted allocation whose provider authority was independently
    /// proved. The retained source generation and binding remain unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_provision: Option<SandboxRuntimeProvisionReservation>,
    /// Current allocation independently verified against the exact retained home
    /// and rendered request when older code lost its original operation record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_provision_generation: Option<u64>,
    pub home_identity: String,
    pub boot_id: Option<String>,
    /// Fresh provider evidence proves the old runtime cannot execute. This is
    /// required for the empty-Agent case with unfinished Workspace preparation.
    pub runtime_process_absent: bool,
    /// Always true: a separate durable receipt is required before suspension.
    pub requires_native_quiescence: bool,
    /// Opaque provider process/source inspection, never interpreted by core.
    pub provider_plan: serde_json::Value,
    pub provider_plan_sha256: String,
    pub conversations: Vec<SandboxRecoveryConversationProof>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxUnpublishedRecoveryState {
    pub operation_id: String,
    pub admitted_at: String,
    pub identity: SandboxRotationIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_predecessor: Option<ActiveOpLease>,
    pub proof: Box<SandboxUnpublishedRecoveryProof>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiescence: Option<SandboxUnpublishedRecoveryQuiescence>,
}

/// Trusted adapter evidence after graceful completion. The provider verifies
/// original history prefixes and files, final persisted histories and process
/// absence, and journals its receipt on the original home for crash replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxUnpublishedRecoveryQuiescence {
    pub operation_id: String,
    pub runtime_id: String,
    pub runtime_generation: u64,
    pub home_identity: String,
    pub boot_id: Option<String>,
    pub provider_plan_sha256: String,
    pub runtime_process_absent: bool,
    pub conversations: Vec<SandboxRecoveryConversationProof>,
    pub completed_at: String,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "SandboxUnpublishedRecoveryQuiescence",
    rename = "SandboxUnpublishedRecoveryQuiescence",
    deny_unknown_fields
)]
struct SandboxUnpublishedRecoveryQuiescenceWire {
    operation_id: String,
    runtime_id: String,
    runtime_generation: u64,
    home_identity: String,
    boot_id: Option<String>,
    provider_plan_sha256: String,
    runtime_process_absent: bool,
    conversations: Vec<SandboxRecoveryConversationProof>,
    completed_at: String,
}

impl Serialize for SandboxUnpublishedRecoveryQuiescence {
    // formal: no decision — Write the existing retained fields through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SandboxUnpublishedRecoveryQuiescenceWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for SandboxUnpublishedRecoveryQuiescence {
    // formal: no decision — Read the existing retained fields through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SandboxUnpublishedRecoveryQuiescenceWire::deserialize(deserializer)
    }
}

impl SandboxUnpublishedRecoveryProof {
    // formal: core — Check the original object count and complete serialized bytes before hashing. | sandbox_operation::provider_plan_object, sandbox_operation::provider_plan_bytes
    pub fn provider_plan_digest(plan: &serde_json::Value) -> Result<String, SandboxModelError> {
        if !crate::sandbox_operation::provider_plan_object(plan.as_object().map(|object| object.len())) {
            return Err(invalid());
        }
        let bytes = serde_json::to_vec(plan).map_err(|_| invalid())?;
        if !crate::sandbox_operation::provider_plan_bytes(&bytes) {
            return Err(invalid());
        }
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    // formal: core — Require native quiescence before hashing and compare the computed digest with the retained value. | sandbox_operation::provider_plan_inputs, sandbox_operation::provider_plan_matches
    pub fn validate_provider_plan(&self) -> Result<(), SandboxModelError> {
        let (plan, expected) = crate::sandbox_operation::provider_plan_inputs(
            self.requires_native_quiescence, &self.provider_plan, &self.provider_plan_sha256,
        ).ok_or_else(invalid)?;
        let computed = Self::provider_plan_digest(plan)?;
        if !crate::sandbox_operation::provider_plan_matches(&computed, expected) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    /// Provider generation independently established during recovery admission.
    pub fn provider_source_generation(&self) -> u64 {
        provider_source_generation(
            self.proof.observed_provision_generation,
            self.proof
                .reserved_provision
                .as_ref()
                .map(|held| held.generation),
            self.proof.runtime_generation,
        )
    }

    // formal: open — Prove retained operation, source and exact conversation lineage.
    pub fn validate_for(
        &self,
        sandbox: &impl UnpublishedRecoverySource,
    ) -> Result<(), SandboxModelError> {
        self.proof.validate_provider_plan()?;
        let source = sandbox.unpublished_recovery_source();
        self.validate_reserved_provision_for(&source)?;
        let operation = source
            .operation
            .filter(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
            .ok_or_else(invalid)?;
        self.identity.validate()?;
        let identity = &self.identity;
        if &identity.sandbox_id != source.sandbox_id
            || &identity.owner != source.owner
            || &identity.profile_id != source.profile_id
            || identity.profile_revision != source.profile_revision
            || identity.profile_digest != source.profile_digest
        {
            return Err(invalid());
        }
        let home = source.home.ok_or_else(invalid)?;
        let conversations = self
            .proof
            .conversations
            .iter()
            .map(|proof| (&proof.agent_id, proof.conversation_id.as_str()))
            .collect::<BTreeSet<_>>();
        if self.operation_id != operation.op_id
            || &self.proof.sandbox_id != source.sandbox_id
            || self.proof.runtime_generation != home.source_generation
            || self.proof.home_identity != home.home_identity
            || (self.proof.boot_id.is_none()
                && (!self.proof.runtime_process_absent || !self.proof.conversations.is_empty()))
            || conversations.len() != self.proof.conversations.len()
            || conversations.len() != identity.agents.len()
            || identity.agents.iter().any(|agent| {
                !conversations.contains(&(&agent.agent_id, agent.conversation_id.as_str()))
            })
        {
            return Err(invalid());
        }
        if let Some(binding) = source.suspended_runtime {
            if self.proof.runtime_id != binding.runtime_id
                || Some(self.proof.runtime_generation) != binding.provision_generation
                || self
                    .proof
                    .boot_id
                    .as_ref()
                    .is_some_and(|boot| binding.boot_id.as_ref().is_some_and(|held| held != boot))
            {
                return Err(invalid());
            }
        }
        let admitted_at = seconds_from_rfc3339(&self.admitted_at).ok_or_else(invalid)?;
        if let Some(receipt) = &self.quiescence {
            self.validate_receipt(receipt)?;
            if seconds_from_rfc3339(&receipt.completed_at)
                .is_none_or(|completed| completed < admitted_at)
            {
                return Err(invalid());
            }
        } else if source.runtime.is_some()
            || source.suspended_runtime.is_none()
            || source.reservation.is_some()
            || (source.generation_high_water != self.proof.runtime_generation
                && (self.proof.boot_id.is_some()
                    || source.generation_high_water < self.proof.runtime_generation))
        {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: open — Prove original operation, runtime, Home, boot and conversation receipt.
    pub fn validate_receipt(
        &self,
        receipt: &SandboxUnpublishedRecoveryQuiescence,
    ) -> Result<(), SandboxModelError> {
        if receipt.operation_id != self.operation_id
            || receipt.runtime_id != self.proof.runtime_id
            || receipt.runtime_generation != self.proof.runtime_generation
            || receipt.home_identity != self.proof.home_identity
            || receipt.boot_id != self.proof.boot_id
            || receipt.provider_plan_sha256 != self.proof.provider_plan_sha256
            || !receipt.runtime_process_absent
            || seconds_from_rfc3339(&receipt.completed_at).is_none()
        {
            return Err(invalid());
        }
        let identities = |proofs: &[SandboxRecoveryConversationProof]| {
            proofs
                .iter()
                .map(|proof| (proof.agent_id.clone(), proof.conversation_id.clone()))
                .collect::<BTreeSet<_>>()
        };
        let actual = identities(&receipt.conversations);
        if actual != identities(&self.proof.conversations)
            || actual.len() != receipt.conversations.len()
            || receipt
                .conversations
                .iter()
                .any(|proof| !valid_sha256(&proof.history_sha256))
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    // formal: core — Check observed generation first, then the original reservation, predecessor and successor. | sandbox_operation::reserved_recovery_valid
    fn validate_reserved_provision_for(
        &self,
        source: &UnpublishedRecoverySourceView<'_>,
    ) -> Result<(), SandboxModelError> {
        self.validate_observed_provision_for(source.generation_high_water)?;
        if !crate::sandbox_operation::reserved_recovery_valid(
            self.proof.reserved_provision.as_ref(),
            self.reserved_predecessor.as_ref(),
            source.operation,
            self.proof.boot_id.as_ref(),
            self.proof.runtime_process_absent,
            &self.proof.conversations,
            self.proof.runtime_generation,
            source.generation_high_water,
            self.quiescence.as_ref(),
        ) {
            return Err(invalid_reservation());
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    // formal: core — Compare the observed allocation to the original source and current high-water mark. | sandbox_operation::observed_recovery_valid
    fn validate_observed_provision_for(
        &self,
        generation_high_water: u64,
    ) -> Result<(), SandboxModelError> {
        if !crate::sandbox_operation::observed_recovery_valid(
            self.proof.observed_provision_generation,
            self.proof.reserved_provision.as_ref(),
            self.proof.boot_id.as_ref(),
            self.proof.runtime_process_absent,
            &self.proof.conversations,
            self.proof.runtime_generation,
            generation_high_water,
            self.quiescence.as_ref(),
        ) {
            return Err(SandboxModelError::invalid_value(
                "sandbox.unpublished_runtime_recovery.observed_provision_generation",
            ));
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryProof {
    // formal: no decision — Pass the complete typed proof to the existing admission checks.
    pub fn validate_for(
        &self,
        snapshot: &impl UnpublishedRecoveryAdmission,
    ) -> Result<(), SandboxStoreError> {
        snapshot.validate_unpublished_proof(self)
    }
}

const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.unpublished_runtime_recovery.quiescence")
}

const fn invalid_reservation() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.unpublished_runtime_recovery.reserved_provision")
}
