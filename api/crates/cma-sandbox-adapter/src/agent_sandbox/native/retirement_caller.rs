//! Retirement keeps the original request and home authority across lost replies.
use crate::{
    retirement::{self},
    retirement_policy::retirement_identity_field_matches,
};

use super::{api_error, model, parse_handle, rejected, unavailable, AgentSandboxClient};
use crate::{provider_model::ProviderSandboxRequest, HomeVolumeAttachment};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::{AdapterError, Result};
use kube::api::DynamicObject;

impl AgentSandboxClient {
    // formal: blocked — Call the existing typed retirement suspension check without Home evidence. | Original Layer 3 typed request and absence checker | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::verified_retirement_requires_suspension_and_absence_of_unlabeled_owned_pods
    pub(crate) async fn verify_retirement_suspension(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        self.verify_retirement_suspension_with_home(runtime, request, None)
            .await
    }

    // formal: blocked — Invalidate the suspend handoff, verify the existing suspension and then prove exact Pod absence. | Layer 3 handoff and native Pod reads | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::verified_retirement_requires_suspension_and_absence_of_unlabeled_owned_pods
    pub(crate) async fn verify_retirement_suspension_with_home(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
    ) -> Result<()> {
        self.suspend_handoff.invalidate(runtime);
        self.verify_suspended_with_home(runtime, request, home)
            .await?;
        let (name, uid) = parse_handle(runtime)?;
        self.pools.prove_member_pods_absent(name, uid).await
    }

    // formal: blocked — Use the original active request and same Home before reading the receiver. | Typed request, Home and provider identity | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::retirement_receiver_rejects_absent_runtime_before_reading_home_or_pod
    pub(crate) async fn retirement_receiver(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<super::PodBinding> {
        self.validate_request(runtime, request)
            .await?
            .ok_or_else(|| unavailable("retirement runtime is absent"))?;
        self.retirement_home(runtime, home, true).await?;
        self.pod_binding(runtime).await
    }

    // formal: blocked — Supply the original identity and Home before returning the qualified probe. | Adapter reads and Layer 3 typed authorities | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::unreachable_retirement_tracks_three_probes_and_rejects_replacement_uid
    pub(crate) async fn retirement_probe_pod(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<(String, Option<super::PodBinding>)> {
        retirement::probe_owned_member(
            self.get(runtime),
            async |object: &DynamicObject| {
                self.validate_retirement_identity(runtime, request, home, object)
                    .await
            },
            self.retirement_home(runtime, home, true),
            async |object: &DynamicObject| self.probe_pod(object).await,
        )
        .await
    }

    // formal: blocked — Supply the original owner and Pod-binding projections. | Adapter named Pod read and Kubernetes Pod | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::unreachable_retirement_tracks_three_probes_and_rejects_replacement_uid
    async fn probe_pod(
        &self,
        object: &DynamicObject,
    ) -> Result<(String, Option<super::PodBinding>)> {
        retirement::probe_pod(
            &self.pods,
            object,
            |pod| self.owned_pod_from_opt(object, pod),
            |pod| model::retirement_pod_binding(object, pod),
        )
        .await
    }

    // formal: blocked — Run the original fixed loopback qualification under the same binding. | Adapter exec and provider status | Preserve the existing caller order. | agent_sandbox::native::http_tests::retirement_loopback_uses_the_captured_pod_and_preserves_a_provider_refusal
    pub(crate) async fn retirement_loopback_unavailable(
        &self,
        binding: &super::PodBinding,
    ) -> Result<bool> {
        Ok(retirement::loopback_unavailable(&self.pods, &binding.pod_name).await?)
    }

    // formal: blocked — Validate the typed request and Home, compare retained identities and confirm the original native Claim. | Layer 3 Home and provider request types | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::verified_retirement_refuses_changed_authority_without_provider_writes
    async fn validate_retirement_identity(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        object: &DynamicObject,
    ) -> Result<()> {
        let (name, uid) = parse_handle(runtime)?;
        let identity = crate::hosted_deployment::provider_request_identity(request)?;
        home.validate_for(&identity.sandbox_id)?;
        let home_identity = home.identity()?;
        if !retirement::retirement_identity_matches(
            object,
            name,
            uid,
            &identity.sandbox_id,
            &identity.generation.to_string(),
            &home_identity,
            request
                .metadata
                .get("cma/home-identity")
                .map(String::as_str),
        ) {
            return Err(rejected("retirement Sandbox or home identity changed"));
        }
        if home.request.policy.is_native_vct() {
            let origin = self.native_runtime_home_origin(runtime, home)?;
            self.pools.member_owned(object, &origin.claim)?;
        }
        Ok(())
    }

    // formal: blocked — Dispatch retirement in verified receiver mode. | Adapter deletion and typed receiver | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::verified_retirement_retries_lost_deletion_without_reconstructing_a_receipt
    pub(crate) async fn retire_verified(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: Option<&cma_sandbox_contract::runtime_retirement::RetirementPod>,
    ) -> Result<()> {
        self.retire_exact(runtime, request, home, receiver, false)
            .await
    }

    // formal: blocked — Dispatch retirement in suspended mode. | Adapter deletion and complete Pod absence | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::verified_retirement_requires_suspension_and_absence_of_unlabeled_owned_pods
    pub(crate) async fn retire_suspended(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        self.retire_exact(runtime, request, home, None, true).await
    }

    // formal: blocked — Validate the typed Home and give Adapter the original retirement effects. | Runtime, Home and receiver protocol types | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::verified_retirement_refuses_changed_authority_without_provider_writes
    async fn retire_exact(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: Option<&cma_sandbox_contract::runtime_retirement::RetirementPod>,
        require_suspended: bool,
    ) -> Result<()> {
        let identity = crate::hosted_deployment::provider_request_identity(request)?;
        home.validate_for(&identity.sandbox_id)?;
        if !retirement_identity_field_matches(
            request
                .metadata
                .get("cma/home-identity")
                .map(String::as_str),
            &home.identity()?,
        ) {
            return Err(rejected(
                "retirement home differs from the original request",
            ));
        }
        retirement::retire_exact(
            self.get(runtime),
            receiver.map(|receiver| {
                crate::retirement_policy::RetirementReceiverFields {
                    uid: &receiver.uid,
                    container_id: receiver.container_id.as_deref(),
                    restart_count: receiver.restart_count,
                }
            }),
            require_suspended,
            async |present| self.retirement_home(runtime, home, present).await,
            async |actual: &DynamicObject| {
                self.validate_retirement_identity(runtime, request, home, actual)
                    .await
            },
            async |actual: &DynamicObject| self.probe_pod(actual).await.map(|observed| observed.0),
            async || {
                let (name, _) = parse_handle(runtime)?;
                self.desired_at(request, name).await
            },
            |actual, desired| self.matches(actual, desired),
            async {
                let (name, uid) = parse_handle(runtime)?;
                self.pools.prove_member_pods_absent(name, uid).await
            },
            async {
                let binding = self.pod_binding(runtime).await?;
                cma_sandbox_contract::runtime_retirement::RetirementPod::try_from(&binding)?;
                Ok(binding)
            },
            async {
                // The persisted origin survives a lost reply and CRD/PVC disappearance.
                if let Some(origin) = home.receipt.native_authority.as_deref() {
                    self.pools.delete_claim(&origin.claim).await?;
                }
                Ok(())
            },
            |object| self.delete_observed(runtime, object),
        )
        .await
    }

    // formal: blocked — Supply the original typed Home, Claim and absence observations for finality. | Layer 3 Home and Claim types | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::finality_rejects_replacements_and_incomplete_observations
    pub(crate) async fn verify_retired(
        &self,
        runtime: &RuntimeHandle,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        retirement::verify_retired(
            async {
                if home.request.policy.is_native_vct() {
                    self.native_runtime_home_origin(runtime, home)?;
                } else {
                    self.retirement_home(runtime, home, false).await?;
                }
                Ok(())
            },
            || self.get(runtime),
            async { self.wait_absent(runtime).await.map(|_| ()) },
            async {
                let origin = match home.receipt.native_authority.as_deref() {
                    Some(origin) => Some(origin.clone()),
                    None => self.retirement_pool_origin(runtime, None).await?,
                };
                if let Some(origin) = origin {
                    if !retirement_claim_home_matches(&origin.claim.request.home, &home.request) {
                        return Err(rejected("retirement claim differs from original home"));
                    }
                    self.pools.wait_claim_absent(&origin.claim).await?;
                }
                Ok(())
            },
            async {
                let (member_name, member_uid) = parse_handle(runtime)?;
                self.pools
                    .prove_retirement_volumes_absent(member_name, member_uid, home)
                    .await
            },
        )
        .await
    }

    // formal: blocked — Qualify the native or legacy Home scope before reading and comparing the same typed attachment. | Layer 3 Home origin, retained scope and provider PVC decoder | Preserve the existing caller order. | agent_sandbox::native::pool::native_home_tests::retirement_finality_tests::finality_reads_home_pvc_by_direct_get_and_refuses_label_less_owned_survivor
    async fn retirement_home(
        &self,
        runtime: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        runtime_present: bool,
    ) -> Result<()> {
        home.validate_for(&home.request.sandbox_id)?;
        let origin = if home.request.policy.is_native_vct() {
            Some(self.native_runtime_home_origin(runtime, home)?)
        } else {
            parse_handle(runtime)?;
            if !crate::retirement_policy::retirement_legacy_scope_matches(
                home.request
                    .scope
                    .as_ref()
                    .map(crate::HomeVolumeScope::as_str),
                self.legacy_home_scope.as_str(),
            ) {
                return Err(rejected(
                    "retirement home belongs to another provider scope",
                ));
            }
            None
        };
        retirement::read_original_volume(
            &self.claims,
            &home.receipt.storage_reference,
            &home.receipt.storage_generation,
            origin.is_some(),
            runtime_present,
            |volume| {
                let observed = if let Some(origin) = origin {
                    self.pools.native_attachment(origin, volume)?
                } else {
                    HomeVolumeAttachment {
                        request: home.request.clone(),
                        receipt: crate::provider::PersistentHomeVolumes::native_home_receipt(
                            &self.config.namespace,
                            &self.config.deployment,
                            &home.request,
                            volume,
                        )?,
                    }
                };
                Ok(observed == *home)
            },
        )
        .await
    }
}

// formal: blocked — Compare the observed and retained typed Claim Home requests. | Full Runtime Wire Home request equality | Require identical policy, volume, Sandbox and scope before awaiting Claim absence. | retirement::tests::retirement_rejects_a_changed_claim_home_request
fn retirement_claim_home_matches(
    observed: &crate::HomeVolumeRequest,
    expected: &crate::HomeVolumeRequest,
) -> bool {
    observed == expected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retirement_rejects_a_changed_claim_home_request() {
        let original = crate::HomeVolumeRequest {
            volume_id: "home".into(),
            sandbox_id: "sandbox".into(),
            policy: crate::HomeVolumePolicy {
                mode: crate::HomeVolumeMode::NativeVctFullHomeV2,
                storage_class: "test".into(),
                capacity_gib: 4,
                template_name: String::new(),
                template_generation: String::new(),
            },
            scope: None,
        };
        assert!(retirement_claim_home_matches(&original, &original));
        let mut changed = original.clone();
        changed.policy.capacity_gib += 1;
        assert!(!retirement_claim_home_matches(&changed, &original));
    }
}
