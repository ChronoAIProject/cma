//! Bind logical runtime authority to an adopted pool member without replacing its Pod template.
use super::runtime_upgrade::{RuntimeUpgradeProof, UPGRADE_ANNOTATION};
use kube::{api::DynamicObject, ResourceExt};

use super::{model, rejected, AgentSandboxPools, NativePoolHomeOrigin, Result, OWNER_LABEL};
use crate::{
    provider::PersistentHomeVolumes,
    provider_model::ProviderSandboxRequest,
    HomeVolumeAttachment,
};
use crate::{
    native_runtime_rendering::{
        prepare_runtime_template, read_legacy_runtime, read_native_runtime, render_runtime,
        retained_runtime_mounts_match, RetainedRuntimeMetadata, RetainedRuntimeVolumeEdit,
    },
    native_runtime_rendering_policy::{
        resumed_runtime_generation, retained_runtime_environment_home_matches,
        retained_runtime_environment_matches, retained_runtime_has_reserved_metadata,
        retained_runtime_identity_matches,
        retained_runtime_launch_matches, retained_runtime_name_matches,
    },
};

pub(super) use crate::native_runtime_rendering::strip_readiness_probe;
pub(crate) use crate::resume_placement::RUNTIME_REQUEST_ANNOTATION;

impl AgentSandboxPools {
    pub(crate) async fn runtime_desired(
        &self,
        origin: &NativePoolHomeOrigin,
        request: &ProviderSandboxRequest,
        name: &str,
    ) -> Result<DynamicObject> {
        self.runtime_desired_with_member(origin, request, name)
            .await
            .map(|(desired, _)| desired)
    }

    // formal: blocked — Read the original Claim, volume and member before rendering. | Kubernetes reads and Layer 3 Home attachment validation | Preserve the native parallel reads with Claim then PVC then member precedence, and the legacy sequential path. | agent_sandbox::pool::native_home_tests::runtime_render_read_tests::native_runtime_render_preserves_claim_then_volume_then_member_error_order
    pub(crate) async fn runtime_desired_with_member(
        &self,
        origin: &NativePoolHomeOrigin,
        request: &ProviderSandboxRequest,
        name: &str,
    ) -> Result<(DynamicObject, Option<DynamicObject>)> {
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &origin.claim.request.home,
        )?;
        if !retained_runtime_name_matches(origin.claim.sandbox_name.as_deref(), name) {
            return Err(rejected(
                "native runtime must retain its original Sandbox name",
            ));
        }
        if origin.claim.request.home.policy.is_native_vct() {
            let storage = origin.storage_reference()?;
            // Rendering still observes the original graph. The later suspension
            // observation and transition CAS must establish their own authority.
            let (desired, member) = read_native_runtime(
                self.observe_claim(&origin.claim),
                &self.volumes,
                &self.members,
                &storage,
                name,
                |volume| {
                    self.volume_candidate(volume, origin, true)?;
                    self.native_attachment(origin, volume)
                },
                |home, member| {
                    self.member_owned(member, &origin.claim)?;
                    if !self.member_spec(member, origin, false)? {
                        return Err(rejected("native runtime home authority changed"));
                    }
                    self.runtime_desired_for_member(origin, &home, request, name, member)
                },
            )
            .await?;
            return Ok((desired, Some(member)));
        }
        // Legacy adoption qualifies the Claim before looking up storage.
        let desired = read_legacy_runtime(
            self.observe_claim(&origin.claim),
            &self.volumes,
            || origin.storage_reference(),
            |volume| {
                self.volume_candidate(volume, origin, true)?;
                let home = HomeVolumeAttachment {
                    request: origin.claim.request.home.clone(),
                    receipt: PersistentHomeVolumes::native_home_receipt(
                        &self.config.namespace,
                        &self.config.deployment,
                        &origin.claim.request.home,
                        volume,
                    )?,
                };
                self.runtime_desired_for_home(origin, &home, request, name)
            },
        )
        .await?;
        Ok((desired, None))
    }

    /// Pure rendering after the caller has verified the exact current home graph.
    pub(crate) fn runtime_desired_for_home(
        &self,
        origin: &NativePoolHomeOrigin,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
        name: &str,
    ) -> Result<DynamicObject> {
        self.runtime_desired_with_upgrade(origin, home, request, name, None)
    }

    pub(crate) fn runtime_desired_for_member(
        &self,
        origin: &NativePoolHomeOrigin,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
        name: &str,
        member: &DynamicObject,
    ) -> Result<DynamicObject> {
        let proof = RuntimeUpgradeProof::from_member(member, origin)?;
        let mut desired =
            self.runtime_desired_with_upgrade(origin, home, request, name, proof.as_ref())?;
        if let Some(placement) =
            super::super::resume_placement::Placement::from_member(member, origin)?
        {
            if let Some(placement) = placement.for_request(request)? {
                placement.apply(&mut desired)?;
            }
        }
        Ok(desired)
    }

    // formal: blocked — Render the qualified retained request from the original pool template and optional upgrade proof. | Layer 3 template planning, Home origin and upgrade codecs | Keep normalization, proof validation, request admission, template choice, and origin/proof encoding in their original order. | agent_sandbox::pool::native_home_tests::resumed_native_vct_rolling_upgrade_accepts_canonical_init_and_rejects_drift
    pub(crate) fn runtime_desired_with_upgrade(
        &self,
        origin: &NativePoolHomeOrigin,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
        name: &str,
        proof: Option<&RuntimeUpgradeProof>,
    ) -> Result<DynamicObject> {
        // Members never carry the direct-POST allocation key in annotations or digests.
        let normalized = crate::agent_sandbox::native::pool_runtime::native_member_request(request)?;
        let request: &ProviderSandboxRequest = &normalized;
        let image = match proof {
            Some(proof) => {
                proof.validate_request(request)?;
                proof.image()
            }
            None => &origin.claim.request.pool.spec.image.uri,
        };
        let generation = validate_request(&self.config.deployment, origin, home, request, image)?;
        let config = model::binding_config(&self.config, &origin.claim.request.pool);
        let spec = if self.static_network_policy_mode {
            let template = model::template_v2(&config, &origin.claim.request.pool.spec)?;
            model::sandbox_spec_v2(&template)
        } else {
            let template = model::template(&config, &origin.claim.request.pool.spec)?;
            model::sandbox_spec(&template, &origin.claim.request.pool)
        };
        let volume_edit = if !origin.claim.request.home.policy.is_native_vct() {
            RetainedRuntimeVolumeEdit::Legacy(super::home::explicit_volumes(origin)?)
        } else if is_resumed_native_vct_generation(origin, generation) {
            RetainedRuntimeVolumeEdit::ResumedNative
        } else {
            RetainedRuntimeVolumeEdit::FreshNative
        };
        let spec = prepare_runtime_template(spec, volume_edit, proof.map(|_| image))?;
        let mut annotations = request.metadata.clone();
        if let Some(proof) = proof {
            annotations.insert(UPGRADE_ANNOTATION.into(), proof.encode()?);
        }
        let origin =
            serde_json::to_string(origin).map_err(|_| rejected("invalid native home origin"))?;
        render_runtime(
            spec,
            request,
            RetainedRuntimeMetadata {
                namespace: &self.config.namespace,
                deployment: &self.config.deployment,
                name,
                origin,
                annotations,
                spec_annotation: super::super::SPEC_ANNOTATION,
            },
            request.funded_until,
        )
        .map_err(Into::into)
    }

    /// Validate persisted request correlation without observing live authority.
    pub(crate) fn validate_runtime_home_request(
        &self,
        origin: &NativePoolHomeOrigin,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        validate_request(
            &self.config.deployment,
            origin,
            home,
            request,
            &origin.claim.request.pool.spec.image.uri,
        )
        .map(|_| ())
    }
}

// formal: blocked — Supply the original typed Home mode and both generations to the resume selection. | Runtime Wire HomeVolumePolicy | Both native VCT modes use the same generation check. Legacy snapshots keep their original template. | agent_sandbox::pool::native_home_tests::resumed_native_vct_rolling_upgrade_accepts_canonical_init_and_rejects_drift
pub(crate) fn is_resumed_native_vct_generation(
    origin: &NativePoolHomeOrigin,
    generation: u64,
) -> bool {
    resumed_runtime_generation(
        origin.claim.request.home.policy.is_native_vct(),
        origin.claim.request.runtime_generation,
        generation,
    )
}

pub(super) fn member_resumed_native_vct(
    member: &DynamicObject,
    origin: &NativePoolHomeOrigin,
) -> bool {
    member
        .annotations()
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|generation| is_resumed_native_vct_generation(origin, generation))
}

// formal: blocked — Validate the original provider request and assignment envelope before rendering. | Layer 3 request codec, digest and Runtime Bootstrap validation | Supply original request fields to each proved gate, returning the first error before each fallible Home read, then validate mounts and the bootstrap envelope. | agent_sandbox::pool::native_home_tests::runtime_render_read_tests::native_runtime_render_refuses_changed_request_identity_and_environment
fn validate_request(
    deployment: &str,
    origin: &NativePoolHomeOrigin,
    home: &HomeVolumeAttachment,
    request: &ProviderSandboxRequest,
    image: &str,
) -> Result<u64> {
    let identity = crate::hosted_deployment::provider_request_identity(request)?;
    let mut unfingerprinted = request.clone();
    unfingerprinted.metadata.remove("cma/spec-sha256");
    let fingerprint = crate::hosted_deployment::provider_request_fingerprint(&unfingerprinted)?;
    let refuse = || rejected("runtime request differs from its admitted native pool/home");
    if !retained_runtime_identity_matches(
        (
            &identity.spec_fingerprint,
            &identity.sandbox_id,
            &identity.runtime_contract,
            identity.generation,
            request.metadata.get(OWNER_LABEL).map(String::as_str),
        ),
        (
            &fingerprint,
            &home.request.sandbox_id,
            cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION,
            origin.claim.request.runtime_generation,
            deployment,
        ),
    ) {
        return Err(refuse());
    }
    if request.metadata.get("cma/home-identity") != Some(&home.identity()?) {
        return Err(refuse());
    }

    let spec = &origin.claim.request.pool.spec;
    let resources_match = request.resource_limits
        == std::collections::BTreeMap::from([
            ("cpu".into(), format!("{}m", spec.cpu_millis)),
            ("memory".into(), format!("{}Mi", spec.memory_mib)),
        ]);
    let metadata_keys: Vec<&str> = request.metadata.keys().map(String::as_str).collect();
    if !retained_runtime_launch_matches(
        (
            &request.image.uri,
            request.entrypoint.first().map(String::as_str),
            request.entrypoint.len(),
            request.timeout,
            resources_match,
            retained_runtime_has_reserved_metadata(&metadata_keys, super::super::SPEC_ANNOTATION),
        ),
        (image, cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM),
    ) {
        return Err(refuse());
    }

    let env = |key| request.env.get(key).map(String::as_str);
    if !retained_runtime_environment_matches(
        (
            env("CHRONO_RUNTIME_CONTRACT"),
            env("CHRONO_SANDBOX_ID"),
            env("CHRONO_RUNTIME_GENERATION"),
        ),
        (
            &identity.runtime_contract,
            &home.request.sandbox_id,
            &identity.generation.to_string(),
        ),
        request.env.contains_key("CHRONO_RUNTIME_CONTROL_TOKEN"),
    ) {
        return Err(refuse());
    }
    if !retained_runtime_environment_home_matches(
        (
            env("CHRONO_RUNTIME_HOME_IDENTITY"),
            env("HOME"),
            env("CHRONO_RUNTIME_HOME"),
        ),
        (&home.identity()?, cma_runtime_wire::runtime::DEFAULT_HOME_DIRECTORY),
    ) {
        return Err(refuse());
    }

    let home_path = home.request.policy.mount_path("/home/cma");
    request.validate_volumes()?;
    if !retained_runtime_mounts_match(&request.volumes, home_path, &home.receipt.storage_reference)
    {
        return Err(rejected(
            "native runtime mounts differ from its original pool home",
        ));
    }
    // Validate the complete assignment envelope before publishing any authority.
    // The real token and Pod UID are inserted only immediately before exec.
    let mut environment = request.env.clone();
    environment.insert("CHRONO_RUNTIME_CONTROL_TOKEN".into(), "0".repeat(64));
    cma_runtime_wire::runtime_bootstrap::RuntimeBootstrapRequest {
        version: cma_runtime_wire::runtime_bootstrap::RUNTIME_BOOTSTRAP_VERSION,
        pod_uid: "pending-pod".into(),
        staging_startup_failure: None,
        staging_startup_confirmed: false,
        environment,
    }
    .validate()?;
    Ok(identity.generation)
}

#[cfg(feature = "test-support")]
impl AgentSandboxPools {
    // formal: blocked — Build the application fixture using its original pool plan and typed Home constructor. | Layer 3 pool model and Home encoding | Keep the typed plan, Claim, member and receipt used by the replay. | agent_sandbox::pool::native_home_tests::runtime_render_read_tests::native_runtime_render_fixture_preserves_the_original_ownership_graph
    pub fn fixture_native_home(
        &self,
        home: crate::HomeVolumeRequest,
        spec: &super::NativePoolSpec,
    ) -> Result<crate::HomeVolumeAttachment> {
        let plan = self.plan(spec)?;
        let request = super::NativePoolClaimRequest {
            pool: super::NativePoolBinding {
                spec: plan.spec,
                pod_policy: plan.pod_policy,
                name: format!("cma-pool-{}", &plan.config_sha256[..48]),
                uid: "fixture-pool".into(),
                template_name: format!("cma-template-{}", &plan.config_sha256[..48]),
                template_uid: "fixture-template".into(),
                config_sha256: plan.config_sha256,
            },
            home: home.clone(),
            runtime_generation: 1,
        };
        let claim = super::NativePoolClaim {
            name: model::claim(&self.config, &request)?.name_any(),
            request,
            uid: "claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some("member".into()),
        };
        let origin = NativePoolHomeOrigin::new(claim, "sandbox-uid".into(), "pvc-uid".into());
        let receipt = crate::HomeVolumeReceipt {
            storage_reference: origin.storage_reference()?,
            storage_generation: origin.pvc_uid.clone(),
            native_authority: Some(Box::new(origin)),
            volume_id: home.volume_id.clone(),
            request_sha256: home.computed_sha256(),
        };
        Ok(crate::HomeVolumeAttachment {
            request: home,
            receipt,
        })
    }

    // formal: blocked — Encode the retained provider fixtures after rendering the application request. | Layer 3 pool model, request rendering and fixture serialization | Preserve Claim construction before rendering and carry the exact retained names and UIDs to the fixture adapter. | agent_sandbox::pool::native_home_tests::runtime_render_read_tests::native_runtime_render_fixture_preserves_the_original_ownership_graph
    pub fn fixture_native_runtime_objects(
        &self,
        home: &crate::HomeVolumeAttachment,
        request: &crate::provider_model::ProviderSandboxRequest,
    ) -> Result<(serde_json::Value, serde_json::Value, serde_json::Value)> {
        use crate::native_runtime_fixture::{
            assigned_claim, runtime_objects, FixtureHome,
        };

        let origin = home.receipt.native_authority.as_deref().unwrap();
        let name = origin.claim.sandbox_name.as_deref().unwrap();
        let origin_json = serde_json::to_string(origin).unwrap();
        let claim = assigned_claim(
            model::claim(&self.config, &origin.claim.request)?,
            name,
            &origin.claim.uid,
            &origin.claim.resource_version,
            origin_json,
        );
        let member = self.runtime_desired_for_home(origin, home, request, name)?;
        Ok(runtime_objects(
            claim,
            member,
            FixtureHome {
                namespace: &self.config.namespace,
                member_name: name,
                member_uid: &origin.sandbox_uid,
                claim_name: &origin.claim.name,
                claim_uid: &origin.claim.uid,
                pvc_name: &home.receipt.storage_reference,
                pvc_uid: &origin.pvc_uid,
                pool_digest: &origin.claim.request.pool.config_sha256,
                policy: &home.request.policy,
            },
        ))
    }
}
