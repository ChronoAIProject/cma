//! Bootstrap against the image authority observed for this native member.
use super::*;
use crate::{
    provider::ProviderSandboxRequest,
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest},
    HomeVolumeAttachment, HomeVolumeReceipt,
};
use cma_sandbox_adapter::native_assignment;

// formal: no decision — Build the retained Home attachment using the original bound Claim and PVC fields.
fn native_home_coordinates(origin: &NativePoolHomeOrigin) -> Result<HomeVolumeAttachment> {
    let home_request = origin.claim.request.home.clone();
    Ok(HomeVolumeAttachment {
        receipt: HomeVolumeReceipt {
            native_authority: Some(Box::new(origin.clone())),
            volume_id: home_request.volume_id.clone(),
            request_sha256: home_request.computed_sha256(),
            storage_reference: origin.storage_reference()?,
            storage_generation: origin.pvc_uid.clone(),
        },
        request: home_request,
    })
}

impl AgentSandboxClient {
    // formal: core — Preserve the original timeout, provider validation and exact assignment delivery. | cma_sandbox_adapter::native_assignment::assign_native_runtime
    pub(super) async fn assign_native_runtime(
        &self,
        runtime: &RuntimeHandle,
        ready: &(DynamicObject, Pod, PodBinding),
        request: &ProviderSandboxRequest,
        bootstrap: &RuntimeBootstrapRequest,
        origin: &NativePoolHomeOrigin,
        pool_image: bool,
    ) -> Result<(RuntimeBootstrapReceipt, HomeVolumeAttachment)> {
        let home = native_home_coordinates(origin)?;
        let (member, _, expected) = ready;
        let receipt = tokio::time::timeout(assignment::ASSIGN_TIMEOUT, async {
            native_assignment::assign_native_runtime(
                member,
                expected,
                pool_image,
                self.pools
                    .verify_explicit_template_policy(&origin.claim.request.pool),
                || self.validate_assignment(runtime, expected, bootstrap),
                || {
                    self.native_runtime_home_origin(runtime, &home)?;
                    let desired = self.pools.runtime_desired_for_member(
                        origin,
                        &home,
                        request,
                        &expected.sandbox_name,
                        member,
                    )?;
                    self.matches(member, &desired)
                },
                || self.native_runtime_proof(runtime, request, &home),
                |proof| proof,
                |error| error.is_native_pool_binding_hold(),
                |member, policy| self.complete_native_runtime_policy(&home, member, policy),
                || self.deliver_assignment(&expected.pod_name, bootstrap),
                rejected,
            )
            .await
        })
        .await
        .map_err(|_| unavailable("runtime assignment timed out"))??;
        Ok((receipt, home))
    }
}
