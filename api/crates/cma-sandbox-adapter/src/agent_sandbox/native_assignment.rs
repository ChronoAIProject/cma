//! Bootstrap against the image authority observed for this native member.
use super::*;
use crate::{
    provider::ProviderSandboxRequest,
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest},
    HomeVolumeAttachment, HomeVolumeReceipt,
};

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
        let receipt = tokio::time::timeout(assignment::ASSIGN_TIMEOUT, async {
            let mut timing = super::provision_timing::ProvisionTiming::new();
            let (member, _, expected) = ready;
            let (policy, before) = tokio::join!(
                self.pools
                    .verify_explicit_template_policy(&origin.claim.request.pool),
                async {
                    self.validate_assignment(runtime, expected, bootstrap)?;
                    if pool_image {
                        self.native_runtime_home_origin(runtime, &home)?;
                        let desired = self.pools.runtime_desired_for_member(
                            origin,
                            &home,
                            request,
                            &expected.sandbox_name,
                            member,
                        )?;
                        self.matches(member, &desired)?;
                        Ok(None)
                    } else {
                        self.native_runtime_proof(runtime, request, &home)
                            .await
                            .map(Some)
                    }
                },
            );
            let before = before.map_err(|error| match &policy {
                Err(policy) if !policy.is_native_pool_binding_hold() => policy.clone(),
                _ => error,
            })?;
            self.complete_native_runtime_policy(
                &home,
                before.as_ref().map_or(member, |proof| proof.member()),
                policy,
            )?;
            if before.as_ref().is_some_and(|proof| proof.pod() != expected) {
                return Err(rejected("Sandbox Pod changed before runtime assignment"));
            }
            timing.completed("assignment_before_proof");
            let receipt = self
                .deliver_assignment(&expected.pod_name, bootstrap)
                .await?;
            timing.completed("assignment_delivery");
            if let Some(before) = before {
                let after = self.native_runtime_proof(runtime, request, &home).await?;
                if after.pod() != expected
                    || before.member().annotations() != after.member().annotations()
                    || before.member().data["spec"] != after.member().data["spec"]
                {
                    return Err(rejected("Sandbox changed during runtime assignment"));
                }
                timing.completed("assignment_after_proof");
            }
            Ok(receipt)
        })
        .await
        .map_err(|_| unavailable("runtime assignment timed out"))??;
        Ok((receipt, home))
    }
}
