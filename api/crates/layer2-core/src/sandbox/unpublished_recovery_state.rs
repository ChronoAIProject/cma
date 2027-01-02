//! Durable barrier between recovery admission and old-runtime suspension.

use std::collections::BTreeSet;

use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_history_set, image_recovery_identity, image_recovery_progress, image_recovery_receipt,
    image_unpublished_binding, ImageRecoveryIdentity, ImageRecoveryPin, PublishedBinding,
};
use cma_sandbox_domain::home_recovery::unpublished_runtime_stopped;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    Sandbox, SandboxModelError, SandboxRecoveryConversationProof, SandboxRotationIdentity,
    SandboxStatus, SandboxUnpublishedRecoveryProof,
};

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
    // formal: blocked — Check the provider object and bound the serialized plan before hashing it. | JSON and digest boundary | Apply image_plan_size to the actual fields and bytes, then retain the original SHA-256 digest. | sandbox::unpublished_recovery::tests::provider_plan_rejects_empty_and_oversize_objects
    pub fn provider_plan_digest(plan: &serde_json::Value) -> Result<String, SandboxModelError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::image_plan_size;
        let fields = plan.as_object().map(|object| object.len());
        if !image_plan_size(fields, None) {
            return Err(invalid());
        }
        let bytes = serde_json::to_vec(plan).map_err(|_| invalid())?;
        if !image_plan_size(fields, Some(bytes.len())) {
            return Err(invalid());
        }
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    // formal: blocked — Check the required plan against its original digest. | JSON and digest boundary | Pass the actual quiescence requirement and encoded digest to image_plan_digest. | sandbox::unpublished_recovery::tests::provider_plan_rejects_empty_and_oversize_objects
    pub(super) fn validate_provider_plan(&self) -> Result<(), SandboxModelError> {
        let digest = self.requires_native_quiescence
            .then(|| Self::provider_plan_digest(&self.provider_plan))
            .transpose()?;
        if !cma_operation_runner::fenced_timeout::image_update_rules::image_plan_digest(
            self.requires_native_quiescence,
            &self.provider_plan_sha256,
            digest.as_deref(),
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl SandboxUnpublishedRecoveryState {
    /// Provider generation independently established during recovery admission.
    // formal: no decision — Use cma_operation_runner::fenced_timeout::image_update_rules::image_provider_generation on the original observed, reserved and runtime generations.
    pub fn provider_source_generation(&self) -> u64 {
        cma_operation_runner::fenced_timeout::image_update_rules::image_provider_generation(
            self.proof.observed_provision_generation,
            self.proof.reserved_provision.as_ref().map(|held| held.generation),
            self.proof.runtime_generation,
        )
    }

    // formal: blocked — Validate the original recovery plan, then its exact parent, source, conversations and receipt. | Sandbox aggregate validation | Apply image_recovery_identity, image_unpublished_binding, image_history_set and image_recovery_progress to the original fields. | sandbox::unpublished_recovery::tests::admission_cannot_suspend_or_advance_until_quiescence_is_durable
    pub fn validate_for(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        self.proof.validate_provider_plan()?;
        self.validate_reserved_provision_for(sandbox)?;
        let operation = sandbox
            .in_flight_operation()
            .filter(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
            .ok_or_else(invalid)?;
        self.identity.validate()?;
        let identity = &self.identity;
        if !image_recovery_identity(
            ImageRecoveryIdentity {
                sandbox: identity.sandbox_id.as_str(),
                owner: identity.owner.as_str(),
                profile: identity.profile_id.as_str(),
                revision: identity.profile_revision,
                digest: &identity.profile_digest,
            },
            ImageRecoveryIdentity {
                sandbox: sandbox.id.as_str(),
                owner: sandbox.owner.as_str(),
                profile: sandbox.profile.id.as_str(),
                revision: sandbox.profile.revision,
                digest: &sandbox.profile.digest,
            },
        ) {
            return Err(invalid());
        }
        let source = sandbox.retained_home_recovery().ok_or_else(invalid)?;
        let conversations = history_identities(&self.proof.conversations);
        let expected = identity.agents.iter()
            .map(|agent| (agent.agent_id.as_str(), agent.conversation_id.as_str()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if self.proof.sandbox_id != sandbox.id
            || !image_unpublished_binding(
                self.original_pin(),
                &operation.op_id,
                source.source_generation,
                &source.home_identity,
                self.proof.runtime_process_absent,
                self.proof.conversations.len(),
                sandbox.lifecycle.suspended_runtime.as_ref().map(|binding| PublishedBinding {
                    runtime: &binding.runtime_id,
                    generation: binding.provision_generation,
                    boot: binding.boot_id.as_deref(),
                    image: &binding.runtime_version,
                    bound_at: &binding.bound_at,
                }),
            )
            || !image_history_set(&expected, &conversations, self.proof.conversations.len())
        {
            return Err(invalid());
        }
        let admitted_at = crate::seconds_from_rfc3339(&self.admitted_at).ok_or_else(invalid)?;
        let completed_at = if let Some(receipt) = &self.quiescence {
            self.validate_receipt(receipt)?;
            Some(crate::seconds_from_rfc3339(&receipt.completed_at))
        } else {
            None
        };
        if !image_recovery_progress(
            admitted_at,
            completed_at,
            sandbox.runtime.is_some(),
            sandbox.lifecycle.suspended_runtime.is_some(),
            sandbox.lifecycle.runtime_provision.is_some(),
            sandbox.lifecycle.runtime_generation_high_water,
            self.proof.runtime_generation,
            self.proof.boot_id.is_some(),
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: no decision — Borrow the exact stored operation and original provider proof fields.
    fn original_pin(&self) -> ImageRecoveryPin<'_> {
        ImageRecoveryPin {
            operation: &self.operation_id,
            runtime: &self.proof.runtime_id,
            generation: self.proof.runtime_generation,
            home: &self.proof.home_identity,
            boot: self.proof.boot_id.as_deref(),
            digest: &self.proof.provider_plan_sha256,
        }
    }

    // formal: blocked — Check the exact provider receipt and original conversation set. | History identities and receipts | Use image_recovery_receipt, image_history_set and the canonical history digest rule. | sandbox::unpublished_recovery::tests::graceful_receipt_must_match_original_operation_boot_plan_and_conversations
    fn validate_receipt(
        &self,
        receipt: &SandboxUnpublishedRecoveryQuiescence,
    ) -> Result<(), SandboxModelError> {
        if !image_recovery_receipt(
            self.original_pin(),
            ImageRecoveryPin {
                operation: &receipt.operation_id,
                runtime: &receipt.runtime_id,
                generation: receipt.runtime_generation,
                home: &receipt.home_identity,
                boot: receipt.boot_id.as_deref(),
                digest: &receipt.provider_plan_sha256,
            },
            receipt.runtime_process_absent,
            crate::seconds_from_rfc3339(&receipt.completed_at),
        ) {
            return Err(invalid());
        }
        let actual = history_identities(&receipt.conversations);
        let expected = history_identities(&self.proof.conversations);
        if !image_history_set(&expected, &actual, receipt.conversations.len())
            || receipt.conversations.iter().any(|proof| {
                !cma_types::resource_access::digest_valid(&proof.history_sha256)
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}

// formal: blocked — Collect the original conversation coordinates in their existing set order. | Canonical history ordering | Compare the projected sorted sets with image_history_set and retain the submitted length to detect duplicates. | sandbox::unpublished_recovery::tests::graceful_receipt_must_match_original_operation_boot_plan_and_conversations
fn history_identities(proofs: &[SandboxRecoveryConversationProof]) -> Vec<(&str, &str)> {
    proofs
        .iter()
        .map(|proof| (proof.agent_id.as_str(), proof.conversation_id.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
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
    // formal: blocked — Publish the exact quiescence receipt under the current claim. | Sandbox aggregate and receipt validation | Use image_quiescence_write, validate the original receipt and require image_quiescence_replay before incrementing the revision. | sandbox::unpublished_recovery::tests::graceful_receipt_must_match_original_operation_boot_plan_and_conversations
    pub fn complete_unpublished_runtime_quiescence(
        &mut self,
        receipt: SandboxUnpublishedRecoveryQuiescence,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            image_quiescence_replay, image_quiescence_write,
        };
        self.validate()?;
        let now = crate::seconds_from_rfc3339(&at).ok_or_else(invalid)?;
        let lease = self.in_flight_operation().ok_or_else(invalid)?;
        if !image_quiescence_write(
            lease,
            holder,
            fence,
            &receipt.operation_id,
            now,
            crate::seconds_from_rfc3339(&self.updated_at),
            crate::seconds_from_rfc3339(&receipt.completed_at),
            self.runtime.is_some(),
            self.lifecycle.suspended_runtime.is_some(),
            self.lifecycle.runtime_provision.is_some(),
        ) {
            return Err(invalid());
        }
        let mut next = self.clone();
        let recovery = next
            .lifecycle
            .unpublished_recovery
            .as_mut()
            .ok_or_else(invalid)?;
        recovery.validate_receipt(&receipt)?;
        if !image_quiescence_replay(recovery.quiescence.as_ref().map(|held| held == &receipt)) {
            return Err(invalid());
        }
        recovery.quiescence = Some(receipt);
        next.revision = cma_operation_runner::writer::next_revision(self.revision)
            .ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.unpublished_runtime_recovery.quiescence")
}
