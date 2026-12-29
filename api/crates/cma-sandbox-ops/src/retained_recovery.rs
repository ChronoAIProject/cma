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

use crate::rules::{
    history_digest_valid, history_identities_match, inspection_header, original_boot_present,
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

    // formal: blocked — Async provider and volume ports, legacy snapshot projection, BTreeSet collection and digest library; suspension/read plan, process and history identity qualification and boot classification are proved; complete provider effect ordering remains open | history_identity_rule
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
        let conversations = snapshot
            .agents
            .iter()
            .filter(|agent| agent.status.is_live())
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
        if after != before {
            return Err(D::AuthorityChanged);
        }
        volumes.verify(&home).await.map_err(classify)?;
        let evidence = evidence.map_err(|error| match error {
            AdapterError::RuntimeStartupHold(_)
            | AdapterError::Unavailable(_)
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::TransactionCleanupCapacityExhausted
            | AdapterError::AtCapacity(_) => D::EvidenceUnavailable,
            _ => D::ProviderEvidenceRefused,
        })?;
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
        if !history_identities_match(&expected, &actual, evidence.histories.len())
            || evidence
                .histories
                .iter()
                .any(|h| !history_digest_valid(h.history_sha256.as_bytes()))
            || layer2_core::sandbox::SandboxUnpublishedRecoveryProof::provider_plan_digest(
                &evidence.provider_plan,
            )
            .map_err(|_| D::IncompleteHistory)?
                != evidence.provider_plan_sha256
        {
            return Err(D::IncompleteHistory);
        }
        let disposition = if original_boot_present(source.expected_boot, &status.boot_id) {
            D::RecordedBootPresent
        } else {
            D::ExactBootReplacement
        };
        let proof = reopening.then(|| RetainedReopenProof {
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
            .map_err(|reason| match reason {
                D::EvidenceUnavailable => {
                    SandboxStoreError::Unavailable("retained reopening evidence unavailable".into())
                }
                _ => SandboxStoreError::InvalidTransaction("retained reopening evidence refused"),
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

// formal: blocked — Legacy adapter error conversion and StoreError formatting | retained_observation_rule
fn suspended_error(error: AdapterError) -> SandboxStoreError {
    match classify(error) {
        D::EvidenceUnavailable => SandboxStoreError::Unavailable(
            "suspended native recovery evidence is unavailable".into(),
        ),
        _ => {
            SandboxStoreError::InvalidTransaction("suspended native recovery evidence was refused")
        }
    }
}

// formal: core — Legacy runtime inspection and status validation; exact running identity and contract order use the proved header | rules::inspection_header
fn check<'a>(
    inspection: &'a RuntimeInspection,
    identity: &RuntimeStatusRequest,
    runtime: &str,
) -> Result<&'a layer3_adapter::RuntimeStatus, D> {
    let observed = &inspection.observation;
    match inspection_header(
        &identity.sandbox_id,
        runtime,
        identity.generation,
        &observed.sandbox_id,
        observed.handle.as_str(),
        observed.generation,
        observed.lifecycle.is_running(),
        &observed.runtime_contract,
        RUNTIME_CONTRACT_VERSION,
    ) {
        InspectionHeader::AuthorityChanged => return Err(D::AuthorityChanged),
        InspectionHeader::UnsupportedImage => return Err(D::UnsupportedImageAuthority),
        InspectionHeader::Matching => {}
    }
    let status = inspection.status.as_ref().ok_or(D::EvidenceUnavailable)?;
    status
        .validate_for(identity)
        .map_err(|_| D::AuthorityChanged)?;
    if !recovery_status_ready(status.restore_pending, status.installation_ready) {
        return Err(D::EvidenceUnavailable);
    }
    Ok(status)
}

// formal: blocked — Legacy AdapterError enum mapping of capacity/unavailability versus authority refusal | retained_observation_rule
fn classify(error: AdapterError) -> D {
    match error {
        AdapterError::RuntimeStartupHold(_)
        | AdapterError::Unavailable(_)
        | AdapterError::RuntimeCapacity(_)
        | AdapterError::TransactionCleanupCapacityExhausted
        | AdapterError::AtCapacity(_) => D::EvidenceUnavailable,
        _ => D::AuthorityChanged,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::{RuntimeLifecycle, RuntimeObservation};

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
