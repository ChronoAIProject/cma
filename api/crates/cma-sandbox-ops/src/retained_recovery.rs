//! Fresh same-image observations, separated from update selection and admission.
use std::{collections::BTreeSet, sync::Arc};

use layer2_core::sandbox::{
    RetainedRecoveryDisposition as D, RetainedRecoveryInspector, RetainedRecoverySnapshot,
    RetainedReopenProof, RetainedReopenSnapshot, RetainedReopenVerifier,
    RetainedSuspendedReopenProof, SandboxStoreError,
};
use layer3_adapter::{
    AdapterError, RecoveryConversation, RuntimeHandle, RuntimeInspection,
    RuntimeRecoveryInspectionRequest, RuntimeStatusRequest, SandboxAdapter,
    RUNTIME_CONTRACT_VERSION,
};

use crate::retained_recovery_error::{
    adapter_recovery_failure, suspended_recovery_store_error, SuspendedRecoveryError,
};
use crate::review_rules::{
    reopening_retry, retained_check, RecoveryCheck, RecoveryDisposition, RecoveryFailure,
};
use crate::rules::{
    history_identities_match, inspection_header, original_boot_present, recovery_history_digests,
    recovery_plan_digest, retained_proof_publication,
    recovery_process, recovery_read, recovery_status_ready, retained_observation, suspension_scope,
    InspectionHeader, RecoveryProcess, RecoveryRead, RetainedObservation,
};

pub struct RetainedRuntimeInspector {
    adapter: Arc<dyn SandboxAdapter>,
    deployment: String,
}

impl RetainedRuntimeInspector {
    // formal: no decision — Retain the supplied adapter and deployment identity
    pub fn new(adapter: Arc<dyn SandboxAdapter>, deployment: String) -> Self {
        Self {
            adapter,
            deployment,
        }
    }

    // formal: blocked — Async provider and volume ports, legacy snapshot projection, BTreeSet collection and digest library; Domain is_live supplies statuses, retained_live_agents proves ordered history membership, and proved rules qualify suspension, process and history identity | history_identity_rule
    async fn inspect_source(
        &self,
        snapshot: &RetainedRecoverySnapshot,
        reopening: bool,
    ) -> Result<(D, Option<RetainedReopenProof>), D> {
        let source = snapshot.source()?;
        let home = snapshot
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(D::AuthorityChanged)?;
        let volumes = self
            .adapter
            .home_volumes()
            .ok_or(D::UnsupportedImageAuthority)?;
        volumes.verify(&home).await.map_err(classify)?;
        let request = super::runtime_attachment::retained_runtime_request(
            &snapshot.sandbox,
            source.binding,
            &self.deployment,
        )
        .map_err(classify)?;
        // Running-runtime adoption rejects a suspended graph before returning
        // status. Prove this read-only case through its exact native seam;
        // failure of this probe is never absence or admission authority.
        let suspended = suspension_scope(reopening, snapshot.agents.len())
            && self
                .adapter
                .verify_suspended_runtime(&request)
                .await
                .is_ok();
        if retained_observation(None, suspended, reopening, snapshot.agents.len())
            == RetainedObservation::VerifiedStopped
        {
            volumes.verify(&home).await.map_err(classify)?;
            return Ok((D::ExactSuspendedRuntime, None));
        }
        let before = self
            .adapter
            .inspect_runtime(&request)
            .await
            .map_err(classify)?;
        let running = before
            .as_ref()
            .map(|inspection| inspection.observation.lifecycle.is_running());
        // A missing/running-state observation alone is not loss proof. Only
        // the exact retained native graph in a verified suspended state
        // proves process absence. With no process to read history, even a
        // terminal child keeps this inspection-only branch closed.
        match recovery_read(running, reopening, snapshot.agents.len()) {
            RecoveryRead::EvidenceUnavailable => return Err(D::EvidenceUnavailable),
            RecoveryRead::VerifySuspension => {
                self.adapter
                    .verify_suspended_runtime(&request)
                    .await
                    .map_err(classify)?;
                volumes.verify(&home).await.map_err(classify)?;
                return Ok((D::ExactSuspendedRuntime, None));
            }
            RecoveryRead::History => {}
        }
        let before = before.ok_or(D::EvidenceUnavailable)?;
        let identity = RuntimeStatusRequest {
            sandbox_id: snapshot.sandbox.id.to_string(),
            generation: source.generation,
            home_identity: source.home_identity.clone(),
        };
        let status = check(&before, &identity, &source.binding.runtime_id)?;
        // A replacement's live processes never become recovery permission.
        // Inspection has no stop/quiesce/suspend call, even after owner consent.
        match recovery_process(status.agent_processes, reopening, status.credential_ready) {
            RecoveryProcess::ChildActivity => return Err(D::ChildActivity),
            RecoveryProcess::EvidenceUnavailable => return Err(D::EvidenceUnavailable),
            RecoveryProcess::Quiet => {}
        }
        let live = snapshot
            .agents
            .iter()
            .map(|agent| agent.status.is_live())
            .collect::<Vec<_>>();
        let conversations = crate::rules::retained_live_agents(&live)
            .into_iter()
            .map(|index| &snapshot.agents[index])
            .map(|agent| RecoveryConversation {
                agent_id: agent.id.to_string(),
                conversation_id: agent
                    .conversation
                    .conversation_id
                    .clone()
                    .unwrap_or_default(),
            })
            .collect::<Vec<_>>();
        let history_request = RuntimeRecoveryInspectionRequest {
            runtime: RuntimeHandle::new(&source.binding.runtime_id),
            identity: identity.clone(),
            boot_id: status.boot_id.clone(),
            conversations,
        };
        let recovery = self
            .adapter
            .runtime_recovery()
            .ok_or(D::UnsupportedImageAuthority)?;
        let evidence = if reopening {
            recovery.inspect_idle_reopen(&history_request).await
        } else {
            recovery
                .inspect_recovery(&history_request)
                .await
                .map_err(AdapterError::from)
        };
        // A refused history response is not allowed to conceal native drift.
        let after = self
            .adapter
            .inspect_runtime(&request)
            .await
            .map_err(classify)?
            .ok_or(D::AuthorityChanged)?;
        check(&after, &identity, &source.binding.runtime_id)?;
        if !crate::rules::unchanged_recovery_inspection(
            &inspection_fields(&before),
            &inspection_fields(&after),
        ) {
            return Err(D::AuthorityChanged);
        }
        volumes.verify(&home).await.map_err(classify)?;
        let evidence = evidence.map_err(|error| classify_for(error, true))?;
        let expected = history_request
            .conversations
            .iter()
            .map(|c| (&c.agent_id, &c.conversation_id))
            .collect::<BTreeSet<_>>();
        let actual = evidence
            .histories
            .iter()
            .map(|c| (&c.agent_id, &c.conversation_id))
            .collect::<BTreeSet<_>>();
        let expected = expected
            .into_iter()
            .map(|(agent, conversation)| (agent.as_str(), conversation.as_str()))
            .collect::<Vec<_>>();
        let actual = actual
            .into_iter()
            .map(|(agent, conversation)| (agent.as_str(), conversation.as_str()))
            .collect::<Vec<_>>();
        if !history_identities_match(&expected, &actual, evidence.histories.len()) {
            return Err(D::IncompleteHistory);
        }
        let digests = evidence
            .histories
            .iter()
            .map(|history| history.history_sha256.as_bytes())
            .collect::<Vec<_>>();
        if !recovery_history_digests(&digests) {
            return Err(D::IncompleteHistory);
        }
        let plan_digest = layer2_core::sandbox::SandboxUnpublishedRecoveryProof::provider_plan_digest(
            &evidence.provider_plan,
        )
        .map_err(|_| D::IncompleteHistory)?;
        if !recovery_plan_digest(&plan_digest, &evidence.provider_plan_sha256) {
            return Err(D::IncompleteHistory);
        }
        let disposition = if original_boot_present(source.expected_boot, &status.boot_id) {
            D::RecordedBootPresent
        } else {
            D::ExactBootReplacement
        };
        let proof = retained_proof_publication(reopening).then(|| RetainedReopenProof {
            expected_runtime: source.binding.clone(),
            observed_boot: status.boot_id.clone(),
            home_identity: source.home_identity,
            provider_plan: evidence.provider_plan,
            provider_plan_sha256: evidence.provider_plan_sha256,
            histories: evidence.histories,
        });
        Ok((disposition, proof))
    }
}

// formal: blocked — Project the adapter's nested RuntimeInspection and owner-record types for unchanged_recovery_inspection | unchanged_recovery_inspection_rule
fn inspection_fields(inspection: &RuntimeInspection) -> Vec<crate::rules::RecoveryInspectionField<'_>> {
    use crate::rules::RecoveryInspectionField::{Absent, Counter, Flag, Text};
    use layer3_adapter::owner_protocol::SandboxOwnerRecord;

    let observed = &inspection.observation;
    let mut fields = vec![
        Text(&observed.sandbox_id),
        Counter(observed.generation),
        Text(observed.handle.as_str()),
        Text(&observed.image_sha256),
        Text(&observed.spec_fingerprint),
        Text(&observed.runtime_contract),
        Text(&observed.lifecycle.state),
        observed.lifecycle.reason.as_deref().map_or(Absent, Text),
    ];
    let Some(status) = inspection.status.as_ref() else {
        return fields;
    };
    fields.extend([
        Flag(status.agent_browser),
        Flag(status.agent_filesystem),
        Flag(status.agent_attachment_upload),
        Flag(status.agent_skill_install),
        Flag(status.agent_skill_upgrade),
        Flag(status.agent_model_catalog),
        Flag(status.exact_github_credential_route),
        Flag(status.github_repository_scope),
        Text(&status.sandbox_id),
        Counter(status.generation),
        Text(&status.home_identity),
        Text(&status.boot_id),
        Flag(status.installation_ready),
        Flag(status.credential_ready),
        Flag(status.restore_pending),
        Counter(u64::from(status.agent_processes)),
    ]);
    let Some(watermark) = status.owner_watermark.as_ref() else {
        return fields;
    };
    fields.extend([
        Text(&watermark.receiver.sandbox_id),
        Counter(watermark.receiver.generation),
        Text(&watermark.receiver.home_identity),
        Text(&watermark.receiver.boot_id),
    ]);
    if let SandboxOwnerRecord::Present { owner, retired } = &watermark.record {
        fields.extend([
            Counter(u64::from(owner.protocol)),
            Text(&owner.runtime.sandbox_id),
            Counter(owner.runtime.generation),
            Text(&owner.runtime.home_identity),
            Text(&owner.runtime.boot_id),
            Text(&owner.instance_id),
            Counter(owner.epoch),
            Flag(*retired),
        ]);
    }
    fields
}

#[async_trait::async_trait]
impl RetainedRecoveryInspector for RetainedRuntimeInspector {
    // formal: blocked — Async inspection result and legacy disposition extraction | retained_observation_rule
    async fn inspect(&self, snapshot: &RetainedRecoverySnapshot) -> D {
        self.inspect_source(snapshot, false)
            .await
            .map(|(disposition, _)| disposition)
            .unwrap_or_else(|reason| reason)
    }
}

#[async_trait::async_trait]
impl RetainedReopenVerifier for RetainedRuntimeInspector {
    // formal: blocked — Legacy snapshot validation and async inspection proof mapping; error selection still uses legacy enum | retained_observation_rule
    async fn verify(
        &self,
        snapshot: &RetainedReopenSnapshot,
    ) -> Result<RetainedReopenProof, SandboxStoreError> {
        snapshot.validate()?;
        self.inspect_source(&snapshot.retained, true)
            .await
            .map_err(|reason| {
                if reopening_retry(disposition(reason)) {
                    SandboxStoreError::Unavailable("retained reopening evidence unavailable".into())
                } else {
                    SandboxStoreError::InvalidTransaction("retained reopening evidence refused")
                }
            })?
            .1
            .ok_or(SandboxStoreError::InvalidTransaction(
                "retained reopening proof absent",
            ))
    }

    // formal: blocked — Legacy snapshot source and async exact volume and native suspension verification | retained_observation_rule
    async fn verify_suspended(
        &self,
        snapshot: &RetainedReopenSnapshot,
    ) -> Result<RetainedSuspendedReopenProof, SandboxStoreError> {
        let source = snapshot.suspended_source()?;
        let parent = &snapshot.retained.sandbox;
        let refused = || {
            SandboxStoreError::InvalidTransaction("suspended native recovery authority is absent")
        };
        let home = parent
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(refused)?;
        let volumes = self.adapter.home_volumes().ok_or_else(refused)?;
        let request = super::runtime_attachment::retained_runtime_request(
            parent,
            source.binding,
            &self.deployment,
        )
        .map_err(suspended_error)?;
        volumes.verify(&home).await.map_err(suspended_error)?;
        self.adapter
            .verify_suspended_runtime(&request)
            .await
            .map_err(suspended_error)?;
        volumes.verify(&home).await.map_err(suspended_error)?;
        Ok(RetainedSuspendedReopenProof {
            binding: source.binding.clone(),
            home_identity: source.home_identity,
        })
    }
}

// formal: blocked — Project every legacy retained recovery diagnostic into its exact plain-data counterpart | retained_observation_rule
fn disposition(reason: D) -> RecoveryDisposition {
    match reason {
        D::ActiveLifecycle => RecoveryDisposition::ActiveLifecycle,
        D::RecordedBootPresent => RecoveryDisposition::RecordedBootPresent,
        D::ExactBootReplacement => RecoveryDisposition::ExactBootReplacement,
        D::ExactSuspendedRuntime => RecoveryDisposition::ExactSuspendedRuntime,
        D::EvidenceUnavailable => RecoveryDisposition::EvidenceUnavailable,
        D::AuthorityChanged => RecoveryDisposition::AuthorityChanged,
        D::TerminalFailure => RecoveryDisposition::TerminalFailure,
        D::ChildActivity => RecoveryDisposition::ChildActivity,
        D::UnsupportedImageAuthority => RecoveryDisposition::UnsupportedImageAuthority,
        D::ProviderEvidenceRefused => RecoveryDisposition::ProviderEvidenceRefused,
        D::IncompleteHistory => RecoveryDisposition::IncompleteHistory,
    }
}

// formal: no decision — Pass the exact adapter tag to cma_sandbox_ops::retained_recovery_error::adapter_recovery_failure and project cma_sandbox_ops::retained_recovery_error::suspended_recovery_store_error to the corresponding Store variant and text.
fn suspended_error(error: AdapterError) -> SandboxStoreError {
    let reason = adapter_recovery_failure(adapter_error_tag(&error), false);
    match suspended_recovery_store_error(reason) {
        SuspendedRecoveryError::Unavailable(detail) => SandboxStoreError::Unavailable(detail.into()),
        SuspendedRecoveryError::InvalidTransaction(detail) => {
            SandboxStoreError::InvalidTransaction(detail)
        }
    }
}

// formal: core — Legacy validated runtime status facts feed the proved exact authority, image, identity and readiness refusal order | review_rules::retained_check
fn check<'a>(
    inspection: &'a RuntimeInspection,
    identity: &RuntimeStatusRequest,
    runtime: &str,
) -> Result<&'a layer3_adapter::RuntimeStatus, D> {
    let observed = &inspection.observation;
    let header = inspection_header(
        &identity.sandbox_id,
        runtime,
        identity.generation,
        &observed.sandbox_id,
        observed.handle.as_str(),
        observed.generation,
        observed.lifecycle.is_running(),
        &observed.runtime_contract,
        RUNTIME_CONTRACT_VERSION,
    );
    let status = inspection.status.as_ref();
    let status_facts = status
        .filter(|_| header == InspectionHeader::Matching)
        .map(|status| {
            (
                status.validate_for(identity).is_ok(),
                recovery_status_ready(status.restore_pending, status.installation_ready),
            )
        });
    match retained_check(
        header != InspectionHeader::AuthorityChanged,
        header != InspectionHeader::UnsupportedImage,
        status_facts,
    ) {
        RecoveryCheck::Ready => status.ok_or(D::EvidenceUnavailable),
        RecoveryCheck::AuthorityChanged => Err(D::AuthorityChanged),
        RecoveryCheck::UnsupportedImage => Err(D::UnsupportedImageAuthority),
        RecoveryCheck::EvidenceUnavailable => Err(D::EvidenceUnavailable),
    }
}

// formal: no decision — Pass the non-history route to cma_sandbox_ops::retained_recovery_error::adapter_recovery_failure through classify_for.
fn classify(error: AdapterError) -> D {
    classify_for(error, false)
}

// formal: no decision — Pass the exact adapter tag and history flag to cma_sandbox_ops::retained_recovery_error::adapter_recovery_failure and carry its distinct result into the matching model variant.
fn classify_for(error: AdapterError, history: bool) -> D {
    match adapter_recovery_failure(adapter_error_tag(&error), history) {
        RecoveryFailure::EvidenceUnavailable => D::EvidenceUnavailable,
        RecoveryFailure::AuthorityChanged => D::AuthorityChanged,
        RecoveryFailure::ProviderEvidenceRefused => D::ProviderEvidenceRefused,
    }
}

// formal: no decision — Read the name of the exact AdapterError variant without reading the payload or grouping variants.
fn adapter_error_tag(error: &AdapterError) -> &'static str {
    match error {
        AdapterError::PromptNotWritten(_) => "PromptNotWritten",
        AdapterError::InputAuthorityUnavailable(_) => "InputAuthorityUnavailable",
        AdapterError::Unavailable(_) => "Unavailable",
        AdapterError::DesktopStarting => "DesktopStarting",
        AdapterError::DesktopFailed => "DesktopFailed",
        AdapterError::NativeClaimNotReady(_) => "NativeClaimNotReady",
        AdapterError::Rejected(_) => "Rejected",
        AdapterError::InitializeWorkspaceDiscarded(_) => "InitializeWorkspaceDiscarded",
        AdapterError::AdmittedSandboxSpecDrift => "AdmittedSandboxSpecDrift",
        AdapterError::NativePoolConfigurationDrift => "NativePoolConfigurationDrift",
        AdapterError::NativePoolBindingUidMismatch => "NativePoolBindingUidMismatch",
        AdapterError::NativePoolTargetWatermarkDrift => "NativePoolTargetWatermarkDrift",
        AdapterError::NativePoolTargetSuperseded => "NativePoolTargetSuperseded",
        AdapterError::NativePoolDrainUnrecordedClaim => "NativePoolDrainUnrecordedClaim",
        AdapterError::NativePoolDrainAttachedMember => "NativePoolDrainAttachedMember",
        AdapterError::NativePoolDefinitionAbsent { .. } => "NativePoolDefinitionAbsent",
        AdapterError::AccessRevoked => "AccessRevoked",
        AdapterError::StaleFence { .. } => "StaleFence",
        AdapterError::SkillUpgradeRefused(_) => "SkillUpgradeRefused",
        AdapterError::OperationIdentityConflict(_) => "OperationIdentityConflict",
        AdapterError::RuntimeLedgerHold(_) => "RuntimeLedgerHold",
        AdapterError::RuntimeStartupHold(_) => "RuntimeStartupHold",
        AdapterError::AtCapacity(_) => "AtCapacity",
        AdapterError::TransactionCleanupCapacityExhausted => "TransactionCleanupCapacityExhausted",
        AdapterError::RuntimeCapacity(_) => "RuntimeCapacity",
        AdapterError::Unsupported(_) => "Unsupported",
        AdapterError::RuntimeContractMismatch(_) => "RuntimeContractMismatch",
        AdapterError::RuntimeTargetStartupExited(_) => "RuntimeTargetStartupExited",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::{RuntimeLifecycle, RuntimeObservation};

    #[test]
    fn adapter_error_routes_keep_history_and_store_refusals_distinct() {
        use layer3_adapter::agent_sandbox::{
            RuntimeCapacityFailure, RuntimeCapacityReason, RuntimePermitKind, RuntimeWorkloadClass,
        };
        use layer3_adapter::{RuntimeStartupFailure, RuntimeStartupFailureClass};

        for error in [
            AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
                RuntimeStartupFailureClass::ExitedBeforeServing,
                3,
            )),
            AdapterError::Unavailable("provider stopped responding".into()),
            AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
                kind: RuntimePermitKind::Request,
                class: RuntimeWorkloadClass::Ordinary,
                reason: RuntimeCapacityReason::NativeHttpSessions,
            }),
            AdapterError::TransactionCleanupCapacityExhausted,
            AdapterError::AtCapacity("no spare runtime".into()),
        ] {
            assert_eq!(classify(error.clone()), D::EvidenceUnavailable);
            assert_eq!(classify_for(error.clone(), true), D::EvidenceUnavailable);
            assert_eq!(
                suspended_error(error),
                SandboxStoreError::Unavailable(
                    "suspended native recovery evidence is unavailable".into(),
                ),
            );
        }
        for error in [
            AdapterError::InputAuthorityUnavailable("authority read refused".into()),
            AdapterError::RuntimeLedgerHold("ledger hold".into()),
            AdapterError::AccessRevoked,
        ] {
            assert_eq!(classify(error.clone()), D::AuthorityChanged);
            assert_eq!(classify_for(error.clone(), true), D::ProviderEvidenceRefused);
            assert_eq!(
                suspended_error(error),
                SandboxStoreError::InvalidTransaction(
                    "suspended native recovery evidence was refused",
                ),
            );
        }
    }

    #[test]
    fn incomplete_or_nonrunning_observations_cannot_certify_recovery() {
        let identity = RuntimeStatusRequest {
            sandbox_id: "sandbox".into(),
            generation: 1,
            home_identity: "home".into(),
        };
        let mut inspection = RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: "sandbox".into(),
                generation: 1,
                handle: RuntimeHandle::new("runtime"),
                image_sha256: "image".into(),
                spec_fingerprint: "spec".into(),
                runtime_contract: RUNTIME_CONTRACT_VERSION.into(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: None,
        };
        assert_eq!(
            check(&inspection, &identity, "runtime"),
            Err(D::EvidenceUnavailable)
        );
        for state in ["Stopped", "Suspended", "Lost", "Unknown", ""] {
            inspection.observation.lifecycle.state = state.into();
            assert_eq!(
                check(&inspection, &identity, "runtime"),
                Err(D::AuthorityChanged)
            );
        }
        inspection.observation.lifecycle.state = "Running".into();
        inspection.observation.runtime_contract = "other".into();
        assert_eq!(
            check(&inspection, &identity, "runtime"),
            Err(D::UnsupportedImageAuthority)
        );
        inspection.observation.generation = 2;
        assert_eq!(
            check(&inspection, &identity, "runtime"),
            Err(D::AuthorityChanged)
        );
    }
}
