//! Call-local evidence for a validated native runtime and its original Home.

use cma_runtime_wire::wire::RequestFrame;
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, Api};

use super::{
    model_pod_binding::PodBinding,
    pool::native_proof::NativeHomeRevision,
    runtime_proof_policy::{native_runtime_identities, native_status_reply},
    runtime_recovery::same_retained_binding,
};

// formal: blocked — Borrow the scope carried by the two exact status frames. | Runtime Wire RequestFrame | Keep the original Sandbox ID, generation and Home identity for both status variants. | native_runtime_proof::native_status_routes_both_wire_frames_and_preserves_scope
pub fn native_status_target(frame: &RequestFrame) -> Option<(&str, u64, &str)> {
    match frame {
        RequestFrame::RuntimeStatus(status) => {
            Some((&status.sandbox_id, status.generation, &status.home_identity))
        }
        RequestFrame::PreparedAgentStatus(status) => {
            Some((&status.sandbox_id, status.generation, &status.home_identity))
        }
        _ => None,
    }
}

pub struct NativeRuntimeProof {
    member: DynamicObject,
    pod: PodBinding,
    request_sha256: String,
    home_identity: String,
    home_revision: Option<NativeHomeRevision>,
    home_reused: bool,
}

// formal: blocked — Keep a reply only for the current Pod binding and its original assignment. | Layer 3 assignment lock and retained assignment equality | Recheck the assignment only after proving full Pod binding equality. | native_runtime_proof::native_status_reply_checks_pod_before_assignment
pub fn native_status_reply_is_current(
    observed: &PodBinding,
    assigned: &PodBinding,
    check_assignment: impl FnOnce() -> bool,
) -> bool {
    let same_pod = same_retained_binding(observed, assigned);
    native_status_reply(same_pod, same_pod.then(check_assignment))
}

impl NativeRuntimeProof {
    // formal: no decision — Borrow the exact observed Sandbox from the proof.
    pub fn member(&self) -> &DynamicObject {
        &self.member
    }

    // formal: no decision — Borrow the exact qualified runtime Pod binding.
    pub fn pod(&self) -> &PodBinding {
        &self.pod
    }

    // formal: no decision — Borrow the optional revision of the exact three Home objects.
    pub fn home_revision(&self) -> Option<&NativeHomeRevision> {
        self.home_revision.as_ref()
    }

    // formal: no decision — Carry the original observation's reuse flag.
    pub fn home_reused(&self) -> bool {
        self.home_reused
    }

    // formal: core — Match the original request evidence before resolving the Home identity. | agent_sandbox::runtime_proof_policy::native_runtime_identities
    pub fn matches_identities<E>(
        &self,
        request_digest: impl FnOnce() -> Result<String, E>,
        home_identity: impl FnOnce() -> Result<String, E>,
    ) -> Result<bool, E> {
        let request = request_digest()?;
        if let Some(matches) =
            native_runtime_identities(&self.request_sha256, &request, &self.home_identity, None)
        {
            return Ok(matches);
        }
        Ok(native_runtime_identities(
            &self.request_sha256,
            &request,
            &self.home_identity,
            Some(&home_identity()?),
        )
        .unwrap_or(false))
    }
}

// formal: blocked — Observe the Home and Pod concurrently, then consume Home and member checks before Pod or proof construction. | Kubernetes GET and original provider validators | Forward the exact member and observed Pod. Request digest precedes Home identity at proof construction. | native_runtime_proof::runtime_proof_keeps_home_before_pod_and_request_before_home_identity
pub async fn prove_native_runtime<F, E>(
    pods: &Api<Pod>,
    name: &str,
    home: F,
    qualify_member: impl FnOnce(&DynamicObject) -> Result<(), E>,
    qualify_pod: impl FnOnce(&DynamicObject, Result<Option<Pod>, kube::Error>) -> Result<PodBinding, E>,
    request_digest: impl FnOnce() -> Result<String, E>,
    home_identity: impl FnOnce() -> Result<String, E>,
) -> Result<NativeRuntimeProof, E>
where
    F: std::future::Future<Output = Result<(DynamicObject, Option<NativeHomeRevision>, bool), E>>,
{
    let (home, pod) = tokio::join!(home, pods.get_opt(name));
    let (member, home_revision, home_reused) = home?;
    qualify_member(&member)?;
    let pod = qualify_pod(&member, pod)?;
    Ok(NativeRuntimeProof {
        member,
        pod,
        request_sha256: request_digest()?,
        home_identity: home_identity()?,
        home_revision,
        home_reused,
    })
}
