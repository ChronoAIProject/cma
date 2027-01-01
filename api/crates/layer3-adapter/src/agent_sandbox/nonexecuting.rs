//! Typed Layer 3 ports for provider nonexecuting inspection and CAS suspension.
use cma_sandbox_adapter::{
    nonexecuting::{self, InspectionError, InspectionObservation, InspectionTarget},
    nonexecuting_policy::valid_sandbox_generation,
};
use kube::{api::DynamicObject, ResourceExt};
use sha2::{Digest, Sha256};

use super::{api_error, model, parse_handle, rejected, unavailable, AgentSandboxClient};
use crate::{
    hosted::{IdleBootstrapProof, NonexecutingRuntimeProof},
    provider::ProviderSandboxRequest,
    AdapterError, HomeVolumeAttachment, Result, RuntimeHandle,
};

impl From<InspectionError> for AdapterError {
    // formal: blocked — Preserve Layer 3 Kubernetes error telemetry and exact failure classification. | Typed provider error | Map each Adapter variant to its existing Layer 3 result. | agent_sandbox::nonexecuting::tests::inspection_error_keeps_layer3_refusals
    fn from(error: InspectionError) -> Self {
        match error {
            InspectionError::Provider(error) => api_error(error),
            InspectionError::Rejected(detail) => rejected(detail),
            InspectionError::Unavailable(detail) => unavailable(detail),
        }
    }
}

impl AgentSandboxClient {
    // formal: blocked — Pass the retained, typed Sandbox authority into the Adapter CAS. | Layer 3 request rendering and Adapter suspension | Preserve the exact runtime handle, typed proof and existing wait. | agent_sandbox::pool::backend_tests::assignment_cache::nonexecuting::nonexecuting_suspension_uses_observed_cas_and_keeps_original_home
    pub(crate) async fn suspend_nonexecuting_runtime(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        proof: &NonexecutingRuntimeProof,
    ) -> Result<()> {
        let (name, uid) = parse_handle(runtime)?;
        nonexecuting::suspend_runtime(
            &self.sandboxes,
            name,
            uid,
            proof,
            |proof| &proof.sandbox_resource_version,
            self.desired_at(request, name),
            self.inspect_nonexecuting_runtime(runtime, request, home),
            async |desired: &DynamicObject| self.wait_suspended(runtime, desired).await,
        )
        .await
    }

    // formal: blocked — Retain the original Home, typed provider request and hosted receipt in Adapter inspection. | Layer 3 provider and hosted types | Preserve native Home authority before claiming capacity and pass the existing receipt constructor. | agent_sandbox::pool::backend_tests::assignment_cache::nonexecuting::nonexecuting_proof_reads_original_graph_without_ready_exec_or_runtime_binding
    pub(crate) async fn inspect_nonexecuting_runtime(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<NonexecutingRuntimeProof>> {
        let origin = self.native_runtime_home_origin(runtime, home)?;
        let (name, _) = parse_handle(runtime)?;
        nonexecuting::inspect_runtime(
            &self.pods,
            InspectionTarget {
                name,
                image: &request.image.uri,
                storage: &home.receipt.storage_reference,
            },
            async {
                Ok(self
                    .runtime_capacity
                    .acquire_request(super::RuntimeWorkloadClass::Control)
                    .await?)
            },
            self.pools.prove_native_home(home),
            self.verify_native_runtime_policy(runtime, home),
            |member, policy| {
                let desired = self
                    .pools
                    .runtime_desired_for_member(origin, home, request, name, member)?;
                self.matches(member, &desired)?;
                self.complete_native_runtime_policy(home, member, policy)
            },
            |pod, name, uid| model::owned_pod(pod, &self.config, name, uid),
            model::ready,
            async |pod: &k8s_openapi::api::core::v1::Pod, member: &DynamicObject| {
                self.inspect_idle_bootstrap(pod, member, home, request)
                    .await
            },
            self.get(runtime),
            |observed| build_nonexecuting_proof(runtime, request, home, observed),
        )
        .await
    }
}

// formal: blocked — Build the existing serialized runtime receipt from the original provider evidence. | Hosted receipt and typed request/Home digests | Retain field and rejection order, exact independently validated identifiers and original state bytes for the digest. | agent_sandbox::pool::backend_tests::assignment_cache::nonexecuting::nonexecuting_proof_reads_original_graph_without_ready_exec_or_runtime_binding
fn build_nonexecuting_proof(
    runtime: &RuntimeHandle,
    request: &ProviderSandboxRequest,
    home: &HomeVolumeAttachment,
    observed: InspectionObservation<'_, IdleBootstrapProof>,
) -> Result<NonexecutingRuntimeProof> {
    let member = observed.member;
    let pod = observed.pod;
    Ok(NonexecutingRuntimeProof {
        version: observed.version,
        idle_bootstrap: observed.idle,
        handle: runtime.clone(),
        request_sha256: crate::provider_request_digest(request)?,
        home_identity: home.identity()?,
        sandbox_generation: member
            .metadata
            .generation
            .filter(|value| valid_sandbox_generation(*value))
            .ok_or_else(|| rejected("nonexecuting Sandbox generation missing"))?,
        sandbox_resource_version: nonexecuting::identifier(member.resource_version())?,
        pod_name: nonexecuting::identifier(pod.metadata.name.clone())?,
        pod_uid: nonexecuting::identifier(pod.uid())?,
        pod_resource_version: nonexecuting::identifier(pod.resource_version())?,
        runtime_container_id: observed.container_id,
        runtime_restart_count: observed.restart_count,
        state_sha256: format!("{:x}", Sha256::digest(observed.encoded_state)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspection_error_keeps_layer3_refusals() {
        assert_eq!(
            AdapterError::from(InspectionError::Rejected("bad evidence")),
            AdapterError::Rejected("bad evidence".into()),
        );
        assert_eq!(
            AdapterError::from(InspectionError::Unavailable("temporarily absent")),
            AdapterError::Unavailable("temporarily absent".into()),
        );
        let provider = serde_json::from_value(serde_json::json!({
            "status": "Failure", "message": "fixture", "reason": "TooManyRequests", "code": 429,
        }))
        .unwrap();
        assert_eq!(
            AdapterError::from(InspectionError::Provider(kube::Error::Api(provider))),
            AdapterError::AtCapacity("Kubernetes API throttled the request".into()),
        );
    }
}
