use super::AgentSandboxBackend;
use crate::provider::retained_receiver_rules::{exact_owned_pod, replacement_observation};
use crate::{provider::ProviderSandboxRequest, AdapterError, Result, RuntimeHandle};
use kube::ResourceExt as _;

#[async_trait::async_trait]
impl crate::hosted::HostedRetainedStartupPolicy for AgentSandboxBackend {
    async fn inspect_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<crate::RetainedStartupPolicyPredecessor> {
        self.client
            .observe_retained_startup_policy_predecessor(handle, request, home)
            .await
    }

    // formal: blocked — Bracket the complete stopped-Pod snapshot with the fresh exact member and Home. | Kubernetes driver | retained_receiver::replacement_requires_a_single_owned_pod
    async fn verify_retained_predecessor_absent(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        stopped: &crate::RetainedStartupPolicyPredecessor,
    ) -> Result<()> {
        self.client
            .verify_stopped_predecessor_member(handle, home, stopped)
            .await?;
        let captured = self.captured_predecessor_pod(handle, stopped.generation);
        let owned = self
            .client
            .member_pod_uids(&stopped.uid, captured.as_deref())
            .await?;
        let owned: Vec<_> = owned.iter().map(String::as_str).collect();
        if !exact_owned_pod(&owned, None) {
            return Err(AdapterError::Unavailable(
                "retained predecessor still has an owned Pod".into(),
            ));
        }
        self.client
            .verify_stopped_predecessor_member(handle, home, stopped)
            .await
    }

    // formal: blocked — Bracket verified Runtime status and complete ownership with the same member version and Pod. | Kubernetes graph and supervisor transport | retained_receiver::replacement_requires_a_single_owned_pod
    async fn observe_retained_replacement(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        previous_generation: u64,
        current_boot: &str,
    ) -> Result<crate::RetainedRuntimeReplacement> {
        let missing = || AdapterError::Unavailable("retained replacement is unconfirmed".into());
        let identity = crate::hosted::deployment::provider_request_identity(request)?;
        if current_boot.is_empty()
            || previous_generation == 0
            || identity.generation <= previous_generation
        {
            return Err(missing());
        }
        let before = self
            .client
            .native_runtime_proof(handle, request, home)
            .await?;
        let pod = before.pod();
        let version = before
            .member()
            .resource_version()
            .filter(|version| !version.is_empty())
            .ok_or_else(missing)?;
        let captured = self.captured_predecessor_pod(handle, previous_generation);
        if captured.as_deref() == Some(pod.pod_uid.as_str()) {
            return Err(missing());
        }
        let owned = self
            .client
            .member_pod_uids(&pod.sandbox_uid, captured.as_deref())
            .await?;
        let owned: Vec<_> = owned.iter().map(String::as_str).collect();
        if !exact_owned_pod(&owned, Some(&pod.pod_uid)) {
            return Err(missing());
        }
        let inspection = self
            .inspect_native_context(handle, request, home)
            .await?
            .ok_or_else(missing)?;
        let home_identity = home.identity()?;
        let status = inspection.status.ok_or_else(missing)?;
        status.validate_for(&crate::RuntimeStatusRequest {
            sandbox_id: identity.sandbox_id,
            generation: identity.generation,
            home_identity: home_identity.clone(),
        })?;
        if inspection.observation.handle != *handle
            || !inspection.observation.lifecycle.is_running()
            || status.boot_id != current_boot
        {
            return Err(missing());
        }
        let after = self
            .client
            .native_runtime_proof(handle, request, home)
            .await?;
        let reread_version = after.member().resource_version().unwrap_or_default();
        if !replacement_observation(
            previous_generation,
            identity.generation,
            &version,
            &reread_version,
            &pod.pod_uid,
            &after.pod().pod_uid,
        ) || after.pod() != pod
        {
            return Err(missing());
        }
        Ok(crate::RetainedRuntimeReplacement {
            member_uid: pod.sandbox_uid.clone(),
            resource_version: version,
            pod_uid: pod.pod_uid.clone(),
            generation: identity.generation,
            boot_id: status.boot_id,
            home_identity,
        })
    }

    async fn upgrade_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        self.client
            .upgrade_retained_startup_policy(handle, previous, home, admission)
            .await?;
        if let Some(until) = next.funded_until {
            self.client
                .set_runtime_deadline(handle, next, until)
                .await?;
        }
        let target = crate::agent_sandbox::TargetStartupExpectation {
            sandbox_uid: admission.predecessor.uid.clone(),
            generation: admission.successor_generation,
            target_image: admission.target_image.to_owned(),
        };
        self.bind_resumed(handle, next, super::binding::Readiness::Upgrade(&target))
            .await
    }

    async fn park_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        self.client
            .park_retained_startup_policy(handle, previous, home, admission)
            .await
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<crate::RuntimeStartupPolicyObservation> {
        self.transport
            .verify_retained_startup_policy(handle, readback)
            .await
    }
}

impl AgentSandboxBackend {
    // formal: blocked — Preserve a captured exact predecessor Pod even if its owner reference disappears. | backend assignment lock | retained_receiver::replacement_requires_a_single_owned_pod
    fn captured_predecessor_pod(&self, handle: &RuntimeHandle, generation: u64) -> Option<String> {
        self.assignments
            .lock()
            .unwrap()
            .get(handle)
            .filter(|assignment| assignment.pod.runtime_generation == Some(generation))
            .map(|assignment| assignment.pod.pod_uid.clone())
    }
}
