//! Read-only inspection of the retained runtime before Supervisor startup.

use crate::idle_bootstrap::{
    decode_idle_bootstrap, idle_bootstrap_container, idle_bootstrap_image, IDLE_BOOTSTRAP_SCRIPT,
};
use k8s_openapi::api::core::v1::Pod;
use kube::ResourceExt;

use crate::nonexecuting::validated_runtime_container;

use super::{rejected, AgentSandboxClient};
use crate::{
    hosted::RuntimeRecoveryCommand, nonexecuting_evidence::IdleBootstrapProof,
    provider_model::ProviderSandboxRequest, HomeVolumeAttachment,
};
use cma_sandbox_contract::error::Result;

impl AgentSandboxClient {
    // formal: blocked — Inspect only the qualified image and owned running container, and retain the original process proof. | Layer 3 provider inspection and bootstrap decoding | Preserve the existing image and runtime evidence checks before the fixed read. | agent_sandbox::pool::backend_tests::assignment_cache::nonexecuting::idle_bootstrap::idle_proof_requires_exact_graph_then_inspects_without_assignment_or_write
    pub(super) async fn inspect_idle_bootstrap(
        &self,
        pod: &Pod,
        member: &kube::api::DynamicObject,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<(String, i32, IdleBootstrapProof)>> {
        if !idle_bootstrap_image(request.image.uri.as_bytes()) {
            return Ok(None);
        }
        let Some(container) = validated_runtime_container(
            pod,
            member,
            &request.image.uri,
            &home.receipt.storage_reference,
        )?
        else {
            return Ok(None);
        };
        let Some((id, restarts)) = idle_bootstrap_container(container).map_err(rejected)? else {
            return Ok(None);
        };
        let command = RuntimeRecoveryCommand {
            program: "/usr/bin/python3".into(),
            args: vec!["-I".into(), "-c".into(), IDLE_BOOTSTRAP_SCRIPT.into()],
            input: vec![],
        };
        let output = self.inspect_pod(&pod.name_any(), &command).await?;
        decode_idle_bootstrap(&output, |proof: &IdleBootstrapProof| {
            (
                proof.version,
                proof.pid_start_ticks,
                proof.binary_sha256.as_str(),
                proof.process_sha256.as_bytes(),
            )
        })
        .map(|proof| proof.map(|proof| (id.to_owned(), restarts, proof)))
        .map_err(rejected)
    }
}
