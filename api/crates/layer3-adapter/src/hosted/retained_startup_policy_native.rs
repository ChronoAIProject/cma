use super::AgentSandboxBackend;
use crate::provider::retained_receiver_rules::{
    exact_owned_pod, replacement_member, replacement_observation, retained_pod_capture, retained_runtime_boot,
    retained_successor, RetainedPodBinding, RetainedRuntimeIdentity, RetainedRuntimeStatus,
};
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

    // formal: blocked — Bind the verified Runtime status to the exact member and Pod before and after the status exchange. | blocked | Provider reads and authenticated Runtime status bracket the two Pod bindings and member revisions checked by retained_pod_capture. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn capture_retained_runtime_pod(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        boot: &str,
    ) -> Result<Option<crate::RetainedRuntimePod>> {
        let identity = crate::hosted::deployment::provider_request_identity(request)?;
        let before = self
            .client
            .native_runtime_proof(handle, request, home)
            .await?;
        let Some(inspection) = self.inspect_native_context(handle, request, home).await? else {
            return Ok(None);
        };
        let Some(status) = inspection.status else {
            return Ok(None);
        };
        let home_identity = home.identity()?;
        status.validate_for(&crate::RuntimeStatusRequest {
            sandbox_id: identity.sandbox_id.clone(),
            generation: identity.generation,
            home_identity: home_identity.clone(),
        })?;
        let after = self
            .client
            .native_runtime_proof(handle, request, home)
            .await?;
        let before_version = before.member().resource_version();
        let after_version = after.member().resource_version();
        let pod = before.pod();
        if !retained_pod_capture(
            before_version.as_deref(),
            after_version.as_deref(),
            retained_pod_binding(pod),
            retained_pod_binding(after.pod()),
            RetainedRuntimeStatus {
                expected_handle: handle.as_str(),
                expected_boot: boot,
                observed_handle: inspection.observation.handle.as_str(),
                observed_boot: &status.boot_id,
                running: inspection.observation.lifecycle.is_running(),
            },
        ) {
            return Ok(None);
        }
        Ok(Some(crate::RetainedRuntimePod {
            sandbox_id: identity.sandbox_id,
            runtime_id: handle.as_str().into(),
            member_uid: pod.sandbox_uid.clone(),
            pod_uid: pod.pod_uid.clone(),
            generation: identity.generation,
            boot_id: status.boot_id,
            home_identity,
            request_sha256: crate::provider_request_digest(request)?,
        }))
    }

    // formal: blocked — Bracket the complete stopped-Pod snapshot with the fresh exact member and Home. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn verify_retained_predecessor_absent(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        stopped: &crate::RetainedStartupPolicyPredecessor,
        captured: &crate::RetainedRuntimePod,
    ) -> Result<()> {
        if captured.runtime_id != handle.as_str()
            || captured.sandbox_id != home.request.sandbox_id.as_str()
            || captured.member_uid != stopped.uid
            || captured.generation != stopped.generation
            || captured.home_identity != stopped.home_identity
            || captured.boot_id.is_empty()
            || captured.pod_uid.is_empty()
            || captured.request_sha256 != stopped.request_sha256
        {
            return Err(AdapterError::Unavailable(
                "retained predecessor Pod is unconfirmed".into(),
            ));
        }
        self.client
            .verify_stopped_predecessor_member(handle, home, stopped)
            .await?;
        let owned = self
            .client
            .member_pod_uids(&stopped.uid, Some(&captured.pod_uid))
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

    // formal: blocked — Bracket verified Runtime status and complete ownership with the same member version and Pod. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn observe_retained_replacement(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        captured: &crate::RetainedRuntimePod,
        current_boot: &str,
    ) -> Result<crate::RetainedRuntimeReplacement> {
        let missing = || AdapterError::Unavailable("retained replacement is unconfirmed".into());
        let identity = crate::hosted::deployment::provider_request_identity(request)?;
        let home_identity = home.identity()?;
        if !retained_successor(
            RetainedRuntimeIdentity {
                sandbox: &captured.sandbox_id,
                runtime: &captured.runtime_id,
                generation: captured.generation,
                boot: &captured.boot_id,
                home: &captured.home_identity,
            },
            RetainedRuntimeIdentity {
                sandbox: &identity.sandbox_id,
                runtime: handle.as_str(),
                generation: identity.generation,
                boot: current_boot,
                home: &home_identity,
            },
            &captured.pod_uid,
        ) {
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
        if !replacement_member(
            &captured.member_uid,
            &captured.pod_uid,
            &pod.sandbox_uid,
            &pod.pod_uid,
        ) {
            return Err(missing());
        }
        let owned = self
            .client
            .member_pod_uids(&pod.sandbox_uid, Some(&captured.pod_uid))
            .await?;
        let owned: Vec<_> = owned.iter().map(String::as_str).collect();
        if !exact_owned_pod(&owned, Some(&pod.pod_uid)) {
            return Err(missing());
        }
        let inspection = self
            .inspect_native_context(handle, request, home)
            .await?
            .ok_or_else(missing)?;
        let status = inspection.status.ok_or_else(missing)?;
        status.validate_for(&crate::RuntimeStatusRequest {
            sandbox_id: identity.sandbox_id,
            generation: identity.generation,
            home_identity: home_identity.clone(),
        })?;
        if !retained_runtime_boot(
            handle.as_str(),
            current_boot,
            inspection.observation.handle.as_str(),
            &status.boot_id,
            inspection.observation.lifecycle.is_running(),
        ) {
            return Err(missing());
        }
        let after = self
            .client
            .native_runtime_proof(handle, request, home)
            .await?;
        let reread_version = after.member().resource_version().unwrap_or_default();
        if !replacement_observation(
            captured.generation,
            identity.generation,
            &version,
            &reread_version,
            retained_pod_binding(pod),
            retained_pod_binding(after.pod()),
        ) {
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

// formal: blocked — Project every field of the provider Pod binding. | std::net::IpAddr | Carry the address family and exact address bits into the replacement rule. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
fn retained_pod_binding(pod: &crate::agent_sandbox::PodBinding) -> RetainedPodBinding<'_> {
    let crate::agent_sandbox::PodBinding {
        sandbox_name,
        sandbox_uid,
        pod_name,
        pod_uid,
        pod_ip,
        runtime_generation,
        runtime_container_id,
        runtime_restart_count,
    } = pod;
    let (ipv6, ip_bits) = match pod_ip {
        std::net::IpAddr::V4(ip) => (false, u128::from(ip.to_bits())),
        std::net::IpAddr::V6(ip) => (true, ip.to_bits()),
    };
    RetainedPodBinding {
        sandbox_name,
        sandbox_uid,
        pod_name,
        pod_uid,
        ipv6,
        ip_bits,
        runtime_generation: *runtime_generation,
        runtime_container_id: runtime_container_id.as_deref(),
        runtime_restart_count: *runtime_restart_count,
    }
}
