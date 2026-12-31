//! Composition of model admission with exact retained-home/provider evidence.
use layer2_core::{diagnostic_context::DiagnosticContext, SandboxId};
use layer3_adapter::recovery_diagnostics::{with_refusal_diagnostics, Observation, Reason, Stage};
use std::sync::Arc;

use crate::unpublished_recovery_source::verify_source;
use crate::{
    reconciliation_direct_attempt::direct_store_failure,
    unpublished_recovery_rules::{
        empty_recovery_evidence, legacy_recovery_aged, observe_legacy_recovery_generation,
        recovery_conversation_id, recovery_diagnostic_matches, recovery_proof_diagnostic,
        recovery_without_agents, RecoveryProofDiagnostic,
    },
    unpublished_recovery_source::verify_source_after,
};

use layer2_core::sandbox::{
    SandboxRecoveryConversationProof, SandboxStoreError, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoverySnapshot, SandboxUnpublishedRecoveryVerifier,
};
use layer3_adapter::{
    AdapterError, RecoveryConversation, RecoveryConversationHistory,
    RuntimeRecoveryInspectionError, RuntimeRecoveryInspectionRequest, RuntimeStatusRequest,
    SandboxAdapter,
};

pub struct UnpublishedRuntimeRecovery {
    adapter: Arc<dyn SandboxAdapter>,
    deployment: String,
    refusal_diagnostics_sandbox: Option<SandboxId>,
}

impl UnpublishedRuntimeRecovery {
    // formal: no decision — Retain the supplied provider and deployment with no scoped diagnostic target. | original_evidence_keeps_typed_refusals_and_never_weakens_boot_or_home_proof
    pub fn new(adapter: Arc<dyn SandboxAdapter>, deployment: String) -> Self {
        Self {
            adapter,
            deployment,
            refusal_diagnostics_sandbox: None,
        }
    }

    // formal: no decision — Retain the supplied optional diagnostic Sandbox. | original_evidence_keeps_typed_refusals_and_never_weakens_boot_or_home_proof
    pub fn with_refusal_diagnostics(mut self, sandbox: Option<SandboxId>) -> Self {
        self.refusal_diagnostics_sandbox = sandbox;
        self
    }
}

#[async_trait::async_trait]
impl SandboxUnpublishedRecoveryVerifier for UnpublishedRuntimeRecovery {
    // formal: blocked — Scope the async verification diagnostic to the matched original Sandbox and retain the typed outcome. | recovery_diagnostics and SandboxUnpublishedRecoveryVerifier | recovery_diagnostic_matches, recovery_proof_diagnostic | original_evidence_keeps_typed_refusals_and_never_weakens_boot_or_home_proof
    async fn verify(
        &self,
        snapshot: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<SandboxUnpublishedRecoveryProof, SandboxStoreError> {
        let verify = async {
            let mut observation = Observation::new(Stage::Proof);
            let result = self.verify_snapshot(snapshot).await;
            let failure = result.as_ref().err().map(direct_store_failure);
            observation.finish(match recovery_proof_diagnostic(failure) {
                RecoveryProofDiagnostic::Success => Reason::Success,
                RecoveryProofDiagnostic::Unavailable => Reason::Unavailable,
                RecoveryProofDiagnostic::Ineligible => Reason::Ineligible,
            });
            result
        };
        if recovery_diagnostic_matches(
            self.refusal_diagnostics_sandbox
                .as_ref()
                .map(SandboxId::as_str),
            snapshot.sandbox.id.as_str(),
        ) {
            with_refusal_diagnostics(&DiagnosticContext::current().request_hash, verify).await
        } else {
            verify.await
        }
    }
}

impl UnpublishedRuntimeRecovery {
    // formal: blocked — Read the original provider ports and clock, and use the retained source, age, empty-Agent, evidence and conversation rules before validating the same snapshot. | SandboxAdapter, SystemTime and SandboxUnpublishedRecoverySnapshot | recovery_without_agents, recovery_conversation_id, observe_legacy_recovery_generation | original_evidence_keeps_typed_refusals_and_never_weakens_boot_or_home_proof
    async fn verify_snapshot(
        &self,
        snapshot: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<SandboxUnpublishedRecoveryProof, SandboxStoreError> {
        snapshot.validate()?;
        if snapshot.sandbox.legacy_unpublished_allocation() {
            // Avoid overlap with ordinary bounded assignment calls. This age is
            // not a cancellation receipt: remote assignment can survive a lost
            // exec response, so fresh process/identity proof remains mandatory.
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| refused())?
                .as_secs();
            let failed_at = layer2_core::seconds_from_rfc3339(&snapshot.sandbox.updated_at)
                .ok_or_else(refused)?;
            if !legacy_recovery_aged(now, failed_at) {
                return Err(refused());
            }
        }
        let binding = snapshot
            .sandbox
            .unpublished_recovery_binding()
            .ok_or_else(refused)?;
        if !crate::lifecycle_image::valid_immutable_image(&binding.runtime_version) {
            return Err(SandboxStoreError::InvalidTransaction(
                "the original runtime image could not be verified",
            ));
        }
        let generation = snapshot.runtime_generation()?;
        let home = snapshot.home_identity()?;
        if recovery_without_agents(snapshot.agents.len()) {
            let source = crate::runtime_attachment::retained_runtime_request(
                &snapshot.sandbox,
                binding,
                &self.deployment,
            )
            .map_err(store_failure)?;
            let recovery = self.adapter.runtime_recovery().ok_or_else(refused)?;
            let (evidence, reserved_provision, observed_provision_generation) =
                match recovery.inspect_nonexecuting_recovery(&source).await {
                    Ok(evidence) => (evidence, None, None),
                    Err(error) => {
                        let Some(reserved) =
                            crate::runtime_attachment::reserved_recovery_runtime_request(
                                snapshot,
                                &self.deployment,
                            )
                            .map_err(store_failure)?
                        else {
                            return Err(store_failure(error));
                        };
                        (
                            recovery
                                .inspect_nonexecuting_recovery(&reserved)
                                .await
                                .map_err(store_failure)?,
                            snapshot.recovery_provision_reservation()?.cloned(),
                            observe_legacy_recovery_generation(
                                snapshot.sandbox.legacy_unpublished_allocation(),
                                reserved.generation,
                            ),
                        )
                    }
                };
            if let Some(evidence) = evidence {
                if !empty_recovery_evidence(
                    evidence.runtime_process_absent,
                    evidence.histories.len(),
                ) {
                    return Err(refused());
                }
                let proof = SandboxUnpublishedRecoveryProof {
                    sandbox_id: snapshot.sandbox.id.clone(),
                    runtime_id: binding.runtime_id.clone(),
                    runtime_generation: generation,
                    reserved_provision,
                    observed_provision_generation,
                    home_identity: home,
                    boot_id: None,
                    runtime_process_absent: true,
                    requires_native_quiescence: true,
                    provider_plan: evidence.provider_plan,
                    provider_plan_sha256: evidence.provider_plan_sha256,
                    conversations: vec![],
                };
                proof.validate_for(snapshot)?;
                return Ok(proof);
            }
        }
        let boot = binding.boot_id.clone().ok_or_else(refused)?;
        let live = snapshot
            .agents
            .iter()
            .map(|agent| agent.status.is_live())
            .collect::<Vec<_>>();
        let conversations = crate::rules::retained_live_agents(&live)
            .into_iter()
            .map(|index| &snapshot.agents[index])
            .map(|agent| {
                Ok(RecoveryConversation {
                    agent_id: agent.id.to_string(),
                    conversation_id: recovery_conversation_id(
                        agent.conversation.conversation_id.as_deref(),
                    )
                    .map_err(|()| refused())?
                    .to_owned(),
                })
            })
            .collect::<Result<Vec<_>, SandboxStoreError>>()?;
        let source = RuntimeRecoveryInspectionRequest {
            runtime: layer3_adapter::RuntimeHandle::new(&binding.runtime_id),
            identity: RuntimeStatusRequest {
                sandbox_id: snapshot.sandbox.id.to_string(),
                generation,
                home_identity: home.clone(),
            },
            boot_id: boot.clone(),
            conversations,
        };
        verify_source(
            self.adapter.as_ref(),
            &snapshot.sandbox,
            &source,
            &self.deployment,
        )
        .await
        .map_err(store_failure)?;
        let evidence = self
            .adapter
            .runtime_recovery()
            .ok_or_else(refused)?
            .inspect_recovery(&source)
            .await
            .map_err(|error| match error {
                RuntimeRecoveryInspectionError::Refused => SandboxStoreError::InvalidTransaction(
                    "original runtime recovery evidence refused",
                ),
                RuntimeRecoveryInspectionError::Adapter(error) => store_failure(error),
            })?;
        verify_source_after(
            self.adapter.as_ref(),
            &snapshot.sandbox,
            &source,
            &self.deployment,
        )
        .await
        .map_err(store_failure)?;
        let proof = SandboxUnpublishedRecoveryProof {
            sandbox_id: snapshot.sandbox.id.clone(),
            runtime_id: binding.runtime_id.clone(),
            runtime_generation: generation,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: home,
            boot_id: Some(boot),
            runtime_process_absent: evidence.runtime_process_absent,
            requires_native_quiescence: true,
            provider_plan: evidence.provider_plan,
            provider_plan_sha256: evidence.provider_plan_sha256,
            conversations: histories(evidence.histories)?,
        };
        proof.validate_for(snapshot)?;
        Ok(proof)
    }
}

// formal: no decision — Project the provider history Agent ID, conversation ID and digest in their original order.
pub fn histories(
    histories: Vec<RecoveryConversationHistory>,
) -> Result<Vec<SandboxRecoveryConversationProof>, SandboxStoreError> {
    histories
        .into_iter()
        .map(|history| {
            Ok(SandboxRecoveryConversationProof {
                agent_id: layer2_core::AgentId(history.agent_id),
                conversation_id: history.conversation_id,
                history_sha256: history.history_sha256,
            })
        })
        .collect()
}

// formal: no decision — Construct the fixed authority refusal.
fn refused() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("original recovery authority is incomplete")
}

// formal: blocked — Format the foreign adapter error and preserve the original unavailable conversion. | AdapterError Display | unpublished_recovery::source_verification_keeps_exact_read_order
fn store_failure(error: AdapterError) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
