use crate::{
    native_pool_runtime_admission as admission,
    native_pool_runtime_admission_policy::{
        runtime_admission_claim_matches, runtime_admission_generation, runtime_admission_pool_image,
    },
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};

use super::{
    api_error, handle, pool, rejected, unavailable, AgentSandboxClient, NativePoolClaim,
    NativePoolHomeOrigin, PodBinding, NATIVE_HOME_ANNOTATION,
};
use crate::{provider_model::ProviderSandboxRequest, HomeVolumeAttachment};
use cma_runtime_wire::{
    runtime::RuntimeHandle,
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest, RUNTIME_BOOTSTRAP_VERSION},
};
use cma_sandbox_contract::error::Result;

/// Native pool members are claimed, never POSTed by name. The allocation key names only a
/// direct Sandbox create (`model::desired_at` strips it the same way), so it is validated and
/// dropped: admission, proofs, bindings and later adoption all hash one keyless request.
// formal: blocked — Validate and remove the exact direct allocation key before native admission. | Typed request metadata and original allocation digest | Preserve the original read and effect order. | agent_sandbox::native::pool::backend_tests::assignment_cache::provision_home_tests::first_member_patch_on_every_admission_route_stamps_the_keyless_request_digest
pub(crate) fn native_pool_request(
    mut request: ProviderSandboxRequest,
) -> Result<ProviderSandboxRequest> {
    if let Some(key) = request
        .metadata
        .remove(ProviderSandboxRequest::NATIVE_ALLOCATION_KEY)
    {
        let identity = crate::hosted_deployment::provider_request_identity(&request)?;
        super::model::allocation_sandbox_id(&key, &identity.sandbox_id)?;
    }
    Ok(request)
}

/// Every native member renderer and admission entry point hashes the keyless request; a
/// request without the key is borrowed unchanged.
// formal: blocked — Borrow the original keyless request or validate its normalized equivalent. | Typed provider request | Preserve the original read and effect order. | agent_sandbox::native::pool::backend_tests::assignment_cache::provision_home_tests::first_member_patch_on_every_admission_route_stamps_the_keyless_request_digest
pub(crate) fn native_member_request(
    request: &ProviderSandboxRequest,
) -> Result<std::borrow::Cow<'_, ProviderSandboxRequest>> {
    if !request
        .metadata
        .contains_key(ProviderSandboxRequest::NATIVE_ALLOCATION_KEY)
    {
        return Ok(std::borrow::Cow::Borrowed(request));
    }
    native_pool_request(request.clone()).map(std::borrow::Cow::Owned)
}

impl AgentSandboxClient {
    /// The native VCT pool route: admit, then return the keyless request to bind.
    // formal: blocked — Admit the normalized native provider request with its persisted Home. | Original typed provider request and authority | Preserve the original read and effect order. | agent_sandbox::native::pool::backend_tests::assignment_cache::provision_home_tests::persisted_home_provision_rejects_forged_home_and_request_before_assignment
    pub(crate) async fn provision_native_pool_with_home(
        &self,
        request: ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<(RuntimeHandle, ProviderSandboxRequest)> {
        let request = native_pool_request(request)?;
        let handle = self
            .provision_pool_runtime_with_home(&request, home)
            .await?;
        Ok((handle, request))
    }

    /// The recorded-home native pool route. `None` leaves a direct Sandbox create its keyed
    /// request; a pooled member binds the same keyless request it was admitted with.
    // formal: blocked — Preserve direct Create and persisted Home route selection. | Original typed request and optional origin | Preserve the original read and effect order. | agent_sandbox::native::pool::backend_tests::assignment_cache::provision_home_tests::adapter_and_provider_router_preserve_home_and_both_home_verification_boundaries
    pub(crate) async fn provision_native_pool(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<(RuntimeHandle, ProviderSandboxRequest)>> {
        let keyless = native_pool_request(request.clone())?;
        Ok(self
            .provision_pool_runtime(&keyless)
            .await?
            .map(|handle| (handle, keyless)))
    }

    /// Persisted native VCT identity replaces only PVC/member origin discovery.
    /// Admission still reads the complete live graph and fences its publication.
    // formal: blocked — Require the original persisted native Home before admission. | Layer 3 Home, scope and request identity | Preserve the original read and effect order. | agent_sandbox::native::pool::backend_tests::assignment_cache::provision_home_tests::persisted_home_provision_removes_only_native_origin_discovery_reads
    pub(crate) async fn provision_pool_runtime_with_home(
        &self,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<RuntimeHandle> {
        let normalized = native_member_request(request)?;
        let request: &ProviderSandboxRequest = &normalized;
        request.validate_volumes()?;
        let identity = crate::hosted_deployment::provider_request_identity(request)?;
        home.validate_for(&identity.sandbox_id)?;
        if !home.request.policy.is_native_vct()
            || home.request.scope.as_ref() != Some(&self.native_home_scope)
            || request.metadata.get("cma/home-identity") != Some(&home.identity()?)
        {
            return Err(rejected(
                "native runtime requires its persisted home authority",
            ));
        }
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &home.request,
        )?;
        self.admit_pool_runtime(&origin.claim, home, request).await
    }

    /// Resolve the pool already recorded on a persisted home attachment. No pool
    /// selection, claim creation or replacement home allocation happens here.
    // formal: blocked — Supply the original Home decoder and typed admission to the provider read. | Layer 3 Home and Adapter provider GET | Preserve the original read and effect order. | agent_sandbox::native::pool::runtime_tests::runtime_admission_replays_lost_metadata_write_and_keeps_warm_pod_template
    pub async fn provision_pool_runtime(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeHandle>> {
        let normalized = native_member_request(request)?;
        let request: &ProviderSandboxRequest = &normalized;
        let mut timing = super::provision_timing::ProvisionTiming::new();
        request.validate_volumes()?;
        admission::provision_recorded_home(
            &self.claims,
            &request.volumes,
            |volume| async move {
                let Some(origin) = self.pools.volume_origin(&volume).await? else {
                    return Ok(None);
                };
                let home = if origin.claim.request.home.policy.is_native_vct() {
                    self.pools.native_attachment(&origin, &volume)?
                } else {
                    HomeVolumeAttachment {
                        request: origin.claim.request.home.clone(),
                        receipt: crate::provider::PersistentHomeVolumes::native_home_receipt(
                            &self.config.namespace,
                            &self.config.deployment,
                            &origin.claim.request.home,
                            &volume,
                        )?,
                    }
                };
                if request.metadata.get("cma/home-identity") != Some(&home.identity()?) {
                    return Err(rejected(
                        "native runtime requires the persisted home attachment",
                    ));
                }
                Ok(Some((origin, home)))
            },
            |origin: NativePoolHomeOrigin, home| async move {
                self.admit_pool_runtime(&origin.claim, &home, request).await
            },
            &mut timing,
        )
        .await
    }

    // formal: blocked — Supply exact typed origin and member qualification to the original retained provider discovery. | Layer 3 Home origin and Kubernetes PVC | Preserve the original read and effect order. | agent_sandbox::native::pool::runtime_tests::admitted_runtime_rechecks_claim_ownership_and_original_home_before_adoption_or_retirement
    pub(super) async fn retirement_pool_origin(
        &self,
        runtime: &RuntimeHandle,
        actual: Option<&kube::api::DynamicObject>,
    ) -> Result<Option<NativePoolHomeOrigin>> {
        let (name, uid) = super::parse_handle(runtime)?;
        admission::retirement_origin(
            &self.claims,
            name,
            uid,
            actual,
            |encoded| {
                serde_json::from_str(encoded)
                    .map_err(|_| rejected("invalid native retirement origin"))
            },
            |origin: &NativePoolHomeOrigin, volume| {
                crate::provider::PersistentHomeVolumes::native_home_receipt(
                    &self.config.namespace,
                    &self.config.deployment,
                    &origin.claim.request.home,
                    volume,
                )
                .map(|_| ())
            },
            |origin| {
                origin.validate_for(
                    &self.config.namespace,
                    &self.config.deployment,
                    &origin.claim.request.home,
                )?;
                Ok((&origin.sandbox_uid, origin.claim.sandbox_name.as_deref()))
            },
            |observed, origin| self.pools.member_owned(observed, &origin.claim),
        )
        .await
    }

    /// The caller must persist both the claim receipt and home attachment first.
    /// This only publishes runtime identity; it does not mutate the Pod template
    /// or send a credential to the waiting process.
    // formal: blocked — Bind the original Claim, request and Home to provider publication. | Typed native Claim, Home and policy checks | Preserve the original read and effect order. | agent_sandbox::native::pool::runtime_tests::runtime_admission_refuses_changed_claim_home_image_command_mounts_and_environment
    pub async fn admit_pool_runtime(
        &self,
        original: &NativePoolClaim,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
    ) -> Result<RuntimeHandle> {
        let normalized = native_member_request(request)?;
        let request: &ProviderSandboxRequest = &normalized;
        let mut timing = super::provision_timing::ProvisionTiming::new();
        home.receipt.validate_for(&home.request)?;
        let (current, actual) = if home.request.policy.is_native_vct() {
            home.validate_for(&home.request.sandbox_id)?;
            let origin = home
                .receipt
                .native_authority
                .as_deref()
                .ok_or_else(|| rejected("native home authority missing"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &home.request,
            )?;
            if home.request.scope.as_ref() != Some(&self.native_home_scope)
                || !runtime_admission_claim_matches(
                    (
                        &original.name,
                        &original.uid,
                        original.sandbox_name.as_deref(),
                    ),
                    (
                        &origin.claim.name,
                        &origin.claim.uid,
                        origin.claim.sandbox_name.as_deref(),
                    ),
                )
                || original.request != origin.claim.request
                || !runtime_admission_generation(
                    request
                        .metadata
                        .get("cma/runtime-generation")
                        .map(String::as_str),
                    &original.request.runtime_generation.to_string(),
                )
            {
                return Err(rejected(
                    "native runtime requires its original persisted claim/home",
                ));
            }
            self.pools
                .validate_runtime_home_request(origin, home, request)?;
            // Both proofs are fresh and read-only at this admission boundary.
            // Preserve policy error precedence and the member version fence.
            let actual = crate::native_home_adoption::admit_native_home(
                self.pools
                    .verify_explicit_template_policy(&original.request.pool),
                self.pools.prove_native_home(home),
                crate::AdapterError::is_native_pool_binding_hold,
            )
            .await?;
            timing.completed("admission_policy_and_home_proof");
            (origin.claim.clone(), actual)
        } else {
            self.pools
                .verify_explicit_template_policy(&original.request.pool)
                .await?;
            timing.completed("admission_template_policy");
            if !runtime_admission_generation(
                request
                    .metadata
                    .get("cma/runtime-generation")
                    .map(String::as_str),
                &original.request.runtime_generation.to_string(),
            ) {
                return Err(rejected(
                    "native runtime requires its original persisted claim/home",
                ));
            }
            if self.pools.recover_home(original).await?.as_ref() != Some(home) {
                return Err(rejected(
                    "native runtime requires its original persisted claim/home",
                ));
            }
            let current = self.pools.observe_claim(original).await?;
            let name = current
                .sandbox_name
                .as_deref()
                .ok_or_else(|| unavailable("native claim is not assigned"))?;
            let actual = self.sandboxes.get(name).await.map_err(api_error)?;
            self.pools.member_owned(&actual, &current)?;
            timing.completed("admission_home_proof");
            (current, actual)
        };
        let name = current
            .sandbox_name
            .as_deref()
            .ok_or_else(|| unavailable("native claim is not assigned"))?;
        let origin: NativePoolHomeOrigin = serde_json::from_str(
            actual
                .annotations()
                .get(NATIVE_HOME_ANNOTATION)
                .ok_or_else(|| rejected("native home was not adopted"))?,
        )
        .map_err(|_| rejected("invalid native home origin"))?;
        if origin.claim.uid != current.uid
            || origin.claim.request != current.request
            || origin.claim.sandbox_name != current.sandbox_name
            || origin.pvc_uid != home.receipt.storage_generation
            || !self.pools.member_spec(&actual, &origin, true)?
        {
            return Err(rejected(
                "native runtime has conflicting adoption authority",
            ));
        }
        let desired = if home.request.policy.is_native_vct() {
            self.pools
                .runtime_desired_for_home(&origin, home, request, name)?
        } else {
            self.pools.runtime_desired(&origin, request, name).await?
        };
        admission::publish_runtime(
            &self.sandboxes,
            name,
            &actual,
            &desired,
            &self.config.deployment,
            &request.metadata,
            pool::RUNTIME_REQUEST_ANNOTATION,
            super::SPEC_ANNOTATION,
            home.request.policy.is_native_vct(),
            request.funded_until.is_some(),
            super::model::ready,
            async {
                let failure = if home.request.policy.is_native_vct() {
                    self.pre_bind_startup_failure(&current, &actual).await
                } else {
                    None
                };
                failure
                    .map(crate::AdapterError::RuntimeStartupHold)
                    .unwrap_or_else(|| unavailable("native pool member is not ready"))
            },
            |updated| self.pools.member_owned(updated, &current),
            |updated, desired| self.matches(updated, desired),
            handle,
            &mut timing,
        )
        .await
    }

    /// Recheck Template authority only before transitions that admit work or keys.
    // formal: blocked — Keep original scoped Template authority before accepting work or credentials. | Layer 3 Home and retained upgrade policy | Preserve the original read and effect order. | agent_sandbox::native::pool::network_policy_tests::changed_template_refuses_adoption_assignment_and_resume_before_any_write_or_key_delivery
    pub(crate) async fn verify_explicit_runtime_policy(
        &self,
        object: &kube::api::DynamicObject,
    ) -> Result<()> {
        if let Some(encoded) = object.annotations().get(NATIVE_HOME_ANNOTATION) {
            let origin: NativePoolHomeOrigin = serde_json::from_str(encoded)
                .map_err(|_| rejected("invalid native runtime origin"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &origin.claim.request.home,
            )?;
            if !self.pools.retained_upgrade_policy(object, &origin)? {
                self.pools
                    .verify_explicit_template_policy(&origin.claim.request.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// Called by the hosted backend before binding transport on initial creation,
    /// adoption or resume. Ordinary cold runtimes already carry their environment.
    // formal: blocked — Deliver only the original runtime bootstrap using typed evidence, retaining a staging confirmation only for a qualified fault. | Layer 3 provider request and Runtime Wire bootstrap | Preserve the original read and effect order. | agent_sandbox::native::pool::backend_tests::assignment_cache::bootstrap_proof_tests::native_bootstrap_refuses_changed_live_authority_before_sending_credentials
    pub(crate) async fn assign_pool_runtime(
        &self,
        runtime: &RuntimeHandle,
        ready: &(DynamicObject, Pod, PodBinding),
        request: &ProviderSandboxRequest,
    ) -> Result<
        Option<(
            RuntimeBootstrapReceipt,
            Option<RuntimeBootstrapRequest>,
            Option<HomeVolumeAttachment>,
        )>,
    > {
        let (member, pod, expected) = ready;
        let Some(encoded) = member.annotations().get(NATIVE_HOME_ANNOTATION) else {
            return Ok(None);
        };
        let origin: NativePoolHomeOrigin =
            serde_json::from_str(encoded).map_err(|_| rejected("invalid native runtime origin"))?;
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &origin.claim.request.home,
        )?;
        if !origin.claim.request.home.policy.is_native_vct() {
            self.verify_explicit_runtime_policy(member).await?;
        }
        let mut environment = request.env.clone();
        environment.insert(
            "CHRONO_RUNTIME_CONTROL_TOKEN".into(),
            self.control_token(&expected.sandbox_name),
        );
        let staging_startup_failure = self
            .staging_startup_failure
            .as_ref()
            .filter(|fault| {
                origin.claim.request.home.policy.is_native_vct()
                    && self.runtime_startup_breaker_enabled()
                    && fault.targets_assignment(
                        &origin.claim.request.home.sandbox_id,
                        expected.runtime_restart_count,
                        std::time::SystemTime::now(),
                    )
            })
            .and_then(|fault| {
                fault
                    .clone()
                    .bind_incarnation(expected.runtime_container_id.as_deref()?)
            });
        let bootstrap = RuntimeBootstrapRequest {
            version: RUNTIME_BOOTSTRAP_VERSION,
            pod_uid: expected.pod_uid.clone(),
            environment,
            staging_startup_failure,
            staging_startup_confirmed: false,
        };
        let (receipt, native_home) = if origin.claim.request.home.policy.is_native_vct() {
            // An image update remains pin-authorized even if it returns to the pool digest.
            let upgraded = member
                .annotations()
                .contains_key(pool::runtime_upgrade::UPGRADE_ANNOTATION);
            let pool_image = runtime_admission_pool_image(
                upgraded,
                !upgraded
                    && super::target_startup::runtime_for_image(
                        pod,
                        &origin.claim.request.pool.spec.image.uri,
                    )
                    .and_then(|container| container.state.as_ref()?.running.as_ref())
                    .is_some(),
            );
            let (receipt, home) = self
                .assign_native_runtime(runtime, ready, request, &bootstrap, &origin, pool_image)
                .await?;
            (receipt, Some(home))
        } else {
            self.validate_request(runtime, request)
                .await?
                .ok_or_else(|| unavailable("native Sandbox disappeared before assignment"))?;
            (
                self.assign_runtime(runtime, expected, &bootstrap).await?,
                None,
            )
        };
        let confirmation = bootstrap
            .staging_startup_failure
            .is_some()
            .then_some(bootstrap);
        Ok(Some((receipt, confirmation, native_home)))
    }
}
