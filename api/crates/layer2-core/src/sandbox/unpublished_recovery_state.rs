//! Durable barrier between recovery admission and old-runtime suspension.

use std::collections::BTreeSet;

use cma_sandbox_domain::home_recovery::unpublished_runtime_stopped;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    Sandbox, SandboxModelError, SandboxRecoveryConversationProof, SandboxRotationIdentity,
    SandboxStatus, SandboxUnpublishedRecoveryProof,
};

const MAX_PROVIDER_PLAN_BYTES: usize = 64 * 1024;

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

impl SandboxUnpublishedRecoveryProof {
    pub fn provider_plan_digest(plan: &serde_json::Value) -> Result<String, SandboxModelError> {
        if plan.as_object().is_none_or(|object| object.is_empty()) {
            return Err(invalid());
        }
        let bytes = serde_json::to_vec(plan).map_err(|_| invalid())?;
        if bytes.len() > MAX_PROVIDER_PLAN_BYTES {
            return Err(invalid());
        }
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    pub(super) fn validate_provider_plan(&self) -> Result<(), SandboxModelError> {
        if !self.requires_native_quiescence
            || Self::provider_plan_digest(&self.provider_plan)? != self.provider_plan_sha256
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    /// Provider generation independently established during recovery admission.
    pub fn provider_source_generation(&self) -> u64 {
        self.proof
            .observed_provision_generation
            .or_else(|| {
                self.proof
                    .reserved_provision
                    .as_ref()
                    .map(|held| held.generation)
            })
            .unwrap_or(self.proof.runtime_generation)
    }

    pub fn validate_for(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        self.proof.validate_provider_plan()?;
        self.validate_reserved_provision_for(sandbox)?;
        let operation = sandbox
            .in_flight_operation()
            .filter(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
            .ok_or_else(invalid)?;
        self.identity.validate()?;
        let identity = &self.identity;
        if identity.sandbox_id != sandbox.id
            || identity.owner != sandbox.owner
            || identity.profile_id != sandbox.profile.id
            || identity.profile_revision != sandbox.profile.revision
            || identity.profile_digest != sandbox.profile.digest
        {
            return Err(invalid());
        }
        let source = sandbox.retained_home_recovery().ok_or_else(invalid)?;
        let conversations = self
            .proof
            .conversations
            .iter()
            .map(|proof| (&proof.agent_id, proof.conversation_id.as_str()))
            .collect::<BTreeSet<_>>();
        if self.operation_id != operation.op_id
            || self.proof.sandbox_id != sandbox.id
            || self.proof.runtime_generation != source.source_generation
            || self.proof.home_identity != source.home_identity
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
        if let Some(binding) = &sandbox.lifecycle.suspended_runtime {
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
        let admitted_at = crate::seconds_from_rfc3339(&self.admitted_at).ok_or_else(invalid)?;
        if let Some(receipt) = &self.quiescence {
            self.validate_receipt(receipt)?;
            if crate::seconds_from_rfc3339(&receipt.completed_at)
                .is_none_or(|completed| completed < admitted_at)
            {
                return Err(invalid());
            }
        } else if sandbox.runtime.is_some()
            || sandbox.lifecycle.suspended_runtime.is_none()
            || sandbox.lifecycle.runtime_provision.is_some()
            || (sandbox.lifecycle.runtime_generation_high_water != self.proof.runtime_generation
                && (self.proof.boot_id.is_some()
                    || sandbox.lifecycle.runtime_generation_high_water
                        < self.proof.runtime_generation))
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn validate_receipt(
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
            || crate::seconds_from_rfc3339(&receipt.completed_at).is_none()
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
            || receipt.conversations.iter().any(|proof| {
                proof.history_sha256.len() != 64
                    || !proof
                        .history_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Sandbox {
    /// Recovery admission and receipt publication require their dedicated
    /// transactions. Generic saves may only retain this authority or retire it.
    pub fn validate_unpublished_recovery_save(&self, next: &Self) -> Result<(), SandboxModelError> {
        let retiring = next.lifecycle.unpublished_recovery.is_none()
            && matches!(
                next.status,
                super::SandboxStatus::Retiring | super::SandboxStatus::Retired
            );
        if !retiring
            && (self.lifecycle.unpublished_recovery != next.lifecycle.unpublished_recovery
                || self.lifecycle.failed_provision != next.lifecycle.failed_provision
                || self.lifecycle.unpublished_recovery_attempted
                    != next.lifecycle.unpublished_recovery_attempted)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn validate_unpublished_recovery_successor(
        &self,
        next: &Self,
    ) -> Result<(), SandboxModelError> {
        self.validate_failed_provision_successor(next)?;
        let retiring = matches!(
            next.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        );
        let published_update = self.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::UpdateSandboxImage
                && lease.phase == OpExecPhase::Executing
                && match next.status {
                    SandboxStatus::Active => next.operation_lease() == Some(lease),
                    SandboxStatus::Pausing => next.in_flight_operation().is_some_and(|pause| {
                        self.validate_operation_successor(pause, MajorOpKind::PauseSandbox)
                            .is_ok()
                    }),
                    _ => false,
                }
        }) && next.runtime.as_ref().is_some_and(|runtime| {
            runtime.provision_generation == Some(next.lifecycle.runtime_generation_high_water)
                && self.admitted_runtime_update_target() == Some(runtime.runtime_version.as_str())
                && next.runtime_update_request().is_some_and(|request| {
                    request.target_version == runtime.runtime_version
                        && request.completed_at.is_some()
                        && request.failure.is_none()
                })
        });
        let finishes_incident = retiring || published_update;
        if self.lifecycle.unpublished_recovery_attempted
            && !next.lifecycle.unpublished_recovery_attempted
            && !finishes_incident
        {
            return Err(invalid());
        }
        let Some(current) = &self.lifecycle.unpublished_recovery else {
            return Ok(());
        };
        match &next.lifecycle.unpublished_recovery {
            Some(after)
                if after.operation_id == current.operation_id
                    && after.admitted_at == current.admitted_at
                    && after.identity == current.identity
                    && after.reserved_predecessor == current.reserved_predecessor
                    && after.proof == current.proof
                    && current
                        .quiescence
                        .as_ref()
                        .is_none_or(|receipt| after.quiescence.as_ref() == Some(receipt)) =>
            {
                Ok(())
            }
            None if retiring
                || (current.quiescence.is_some()
                    && (published_update || next.lifecycle.unpublished_recovery_attempted)
                    && next
                        .runtime
                        .as_ref()
                        .and_then(|binding| binding.provision_generation)
                        .is_some_and(|generation| {
                            generation > current.proof.runtime_generation
                        })) =>
            {
                Ok(())
            }
            _ => Err(invalid()),
        }
    }

    /// Call before provider suspension or allocation; ordinary lifecycles pass.
    // formal: blocked — Refuse an unpublished runtime that is invalid or not stopped. | cross-crate call | Sandbox Domain proves unpublished_runtime_stopped. This function validates the recovery record and passes whether it has a stop proof. | sandbox::unpublished_recovery::tests::failed::terminal_failed_allocation_retains_exact_source_and_can_recover_above_reserved_generation
    pub fn require_unpublished_runtime_quiescence(&self) -> Result<(), SandboxModelError> {
        let recorded = self
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .map(|recovery| (recovery.validate_for(self), recovery.quiescence.is_some()));
        if unpublished_runtime_stopped(recorded)? {
            Ok(())
        } else {
            Err(invalid())
        }
    }

    /// Persist this as its own lifecycle transaction before any suspension I/O.
    pub fn complete_unpublished_runtime_quiescence(
        &mut self,
        receipt: SandboxUnpublishedRecoveryQuiescence,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let now = crate::seconds_from_rfc3339(&at).ok_or_else(invalid)?;
        let now_ms = i64::try_from(now)
            .ok()
            .and_then(|seconds| seconds.checked_mul(1000))
            .ok_or_else(invalid)?;
        let lease = self.in_flight_operation().ok_or_else(invalid)?;
        if lease.op_kind != MajorOpKind::UpdateSandboxImage
            || lease.phase != OpExecPhase::Executing
            || lease.owner_member != holder
            || lease.op_fence != fence
            || lease.op_id != receipt.operation_id
            || now_ms >= lease.lease_until_ms
            || now_ms >= lease.deadline_at_ms
            || self.runtime.is_some()
            || self.lifecycle.suspended_runtime.is_none()
            || self.lifecycle.runtime_provision.is_some()
            || crate::seconds_from_rfc3339(&self.updated_at).is_none_or(|updated| now < updated)
            || crate::seconds_from_rfc3339(&receipt.completed_at)
                .is_none_or(|completed| completed > now)
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        let recovery = next
            .lifecycle
            .unpublished_recovery
            .as_mut()
            .ok_or_else(invalid)?;
        recovery.validate_receipt(&receipt)?;
        if recovery
            .quiescence
            .as_ref()
            .is_some_and(|held| held != &receipt)
        {
            return Err(invalid());
        }
        recovery.quiescence = Some(receipt);
        next.revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.unpublished_runtime_recovery.quiescence")
}
