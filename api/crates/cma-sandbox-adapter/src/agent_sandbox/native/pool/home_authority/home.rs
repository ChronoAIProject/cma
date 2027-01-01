//! Adopt the actual pre-created PVC without restarting the warm Pod. The claim
//! records its physical identities before any change to controller ownership.
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::{json, Value};

use super::{
    api_error, claims, model, rejected, unavailable, AgentSandboxPools, NativePoolClaim,
    NativePoolHomeOrigin, Result, API_VERSION, NATIVE_HOME_ANNOTATION,
};
use super::HomeVolumeAttachment;
use crate::provider::PersistentHomeVolumes;
use crate::{
    assignment_policy::assignment_annotations_match,
    legacy_home::{convert_legacy_member, has_readiness_probe, legacy_member_owned, matches_member_spec, retain_legacy_volume},
    legacy_home_policy::{
        legacy_home_owned_pvc_allowed, legacy_home_pvc_lineage_matches, legacy_home_template_edits,
        legacy_home_publication_retained, legacy_home_reuse_volume, legacy_home_member_ready,
        legacy_home_drift_allowed, legacy_home_conversion_matches,
    },
    native_claims_policy::native_claim_assignment_matches,
    native_home_adoption::write_home_annotation,
    native_pvc_policy::{native_pvc_identity_matches, native_pvc_owner_matches},
};

impl AgentSandboxPools {
    /// The original claim receipt must already be durable. Repeated calls advance
    /// a claim-side adoption record; pending controller observation is retryable.
    /// Publish the returned attachment before using it to start an assigned runtime.
    // formal: blocked — Run the original Claim and Home adoption sequence. | Kubernetes reads, CAS and typed receipt | Keep guard, Claim publication, controller readiness, retention and final observation in order. | agent_sandbox::native::pool::home_tests::adoption_preserves_member_and_volume_uids_and_waits_for_controller_before_detaching_disk
    pub async fn adopt_home(&self, original: &NativePoolClaim) -> Result<HomeVolumeAttachment> {
        self.guard_claim_ready(original).await?;
        if original.request.home.policy.is_native_vct() {
            return self.adopt_native_vct(original).await;
        }
        self.verify_explicit_template_policy(&original.request.pool)
            .await?;
        let desired_claim = model::claim_for_receipt(&self.config, original)?;
        if original.name != desired_claim.name_any() {
            return Err(rejected("native claim receipt is invalid"));
        }
        let claim = self.claims.get(&original.name).await.map_err(api_error)?;
        claims::verify_claim(&claim, &desired_claim)?;
        if claim.uid().as_deref() != Some(&original.uid) {
            return Err(rejected("native claim UID changed"));
        }
        let current = claims::receipt(&original.request, &claim)?;
        if !native_claim_assignment_matches(
            original.sandbox_name.as_deref(),
            current.sandbox_name.as_deref(),
        ) {
            return Err(rejected("native claim changed its assigned Sandbox"));
        }
        let name = current
            .sandbox_name
            .as_deref()
            .ok_or_else(|| unavailable("native claim has no assigned Sandbox"))?;
        self.verify_seed(&original.request.home.policy).await?;
        let member = self.members.get(name).await.map_err(api_error)?;
        self.member_owned(&member, &current)?;
        let volume = self
            .volumes
            .get(&format!("home-{name}"))
            .await
            .map_err(api_error)?;
        let origin = if let Some(encoded) = claim.annotations().get(NATIVE_HOME_ANNOTATION) {
            let origin: NativePoolHomeOrigin = serde_json::from_str(encoded)
                .map_err(|_| rejected("native home adoption record is invalid"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &original.request.home,
            )?;
            if origin.claim.request != current.request {
                return Err(rejected("native home adoption authority changed"));
            }
            if !assignment_annotations_match(
                (Some(&origin.claim.name), Some(&origin.claim.uid), origin.claim.sandbox_name.as_deref()),
                (Some(&current.name), Some(&current.uid), current.sandbox_name.as_deref()),
            ) {
                return Err(rejected("native home adoption authority changed"));
            }
            origin
        } else {
            let origin = NativePoolHomeOrigin {
                claim: current.clone(),
                sandbox_uid: member
                    .uid()
                    .ok_or_else(|| rejected("native Sandbox UID missing"))?,
                pvc_uid: volume
                    .uid()
                    .ok_or_else(|| rejected("native pool PVC UID missing"))?,
            };
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &original.request.home,
            )?;
            self.member_spec(&member, &origin, false)?;
            self.volume_candidate(&volume, &origin, false)?;
            // Losing this acknowledgement leaves a recoverable claim-side record.
            // Do not proceed to either physical mutation until it is acknowledged.
            let updated = write_home_annotation(
                &self.claims, &claim.name_any(), &claim, &encode(&origin)?,
            )
            .await?;
            let same_claim = updated.uid() == claim.uid();
            let same_record = if same_claim {
                Some(updated.annotations().get(NATIVE_HOME_ANNOTATION) == Some(&encode(&origin)?))
            } else {
                None
            };
            if !legacy_home_publication_retained(same_claim, same_record) {
                return Err(rejected("native home adoption record was not retained"));
            }
            origin
        };
        if member.uid().as_deref() != Some(&origin.sandbox_uid) {
            return Err(rejected("native pool Sandbox was replaced"));
        }
        self.volume_candidate(&volume, &origin, true)?;
        let converted = self.member_spec(&member, &origin, true)?;
        if !converted {
            convert_legacy_member(
                &self.members, name, &member, &encode(&origin)?, explicit_volumes(&origin)?,
            )
            .await?;
            return Err(unavailable(
                "native home is waiting for controller observation",
            ));
        }
        // Merely deleting a PVC ownerRef is unsafe: an older controller pass
        // reattaches it. Wait until that controller has observed the VCT removal.
        if !super::super::model::ready(&member) {
            return Err(unavailable(
                "native home is waiting for controller observation",
            ));
        }
        let attached = volume
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|refs| !refs.is_empty());
        let retained = if attached {
            let request = &original.request.home;
            let digest = request.computed_sha256();
            let allocation = serde_json::to_string(request).map_err(|_| rejected("invalid home allocation"))?;
            let encoded = encode(&origin)?;
            retain_legacy_volume(
                &self.volumes, &origin.storage_reference()?, &volume, &self.config.deployment,
                &allocation, &digest, &encoded,
            )
            .await?
        } else {
            volume
        };
        let receipt = PersistentHomeVolumes::native_home_receipt(
            &self.config.namespace,
            &self.config.deployment,
            &original.request.home,
            &retained,
        )?;
        if receipt.storage_generation != origin.pvc_uid {
            return Err(rejected("native pool PVC was replaced during adoption"));
        }
        let after = self.members.get(name).await.map_err(api_error)?;
        self.member_owned(&after, &current)?;
        let matches_spec = self.member_spec(&after, &origin, true)?;
        let ready = matches_spec.then(|| super::super::model::ready(&after));
        if !legacy_home_member_ready(matches_spec, ready) {
            return Err(unavailable("native pool changed during home adoption"));
        }
        Ok(HomeVolumeAttachment {
            request: original.request.home.clone(),
            receipt,
        })
    }

    // formal: blocked — Qualify the exact owner of the observed member. | Kubernetes owner references | Preserve the live single-controller check and refusal. | agent_sandbox::native::pool::home_tests::adoption_rejects_replaced_or_foreign_physical_resources_and_pvc_policy_drift
    pub(crate) fn member_owned(
        &self,
        member: &DynamicObject,
        claim: &NativePoolClaim,
    ) -> Result<()> {
        if !legacy_member_owned(
            member,
            (claim.sandbox_name.as_deref().unwrap_or_default(), &self.config.namespace),
            (API_VERSION, &claim.name, &claim.uid),
        ) {
            return Err(rejected(
                "native pool member is not owned by the admitted claim",
            ));
        }
        Ok(())
    }

    // formal: blocked — Check the member against the original and compatible templates. | Kubernetes spec, Serde and typed upgrade | Preserve UID, image, VCT drift and conversion checks in order. | agent_sandbox::native::pool::native_home_tests::resumed_native_vct_rolling_upgrade_accepts_canonical_init_and_rejects_drift
    pub(crate) fn member_spec(
        &self,
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
        allow_converted: bool,
    ) -> Result<bool> {
        if member.uid().as_deref() != Some(&origin.sandbox_uid) {
            return Err(rejected("native Sandbox UID changed"));
        }
        let original_config = model::binding_config(&self.config, &origin.claim.request.pool);
        let template = if self.static_network_policy_mode {
            model::template_v2(&original_config, &origin.claim.request.pool.spec)?
        } else {
            model::template(&original_config, &origin.claim.request.pool.spec)?
        };
        let mut desired = if self.static_network_policy_mode {
            model::sandbox_spec_v2(&template)
        } else {
            model::sandbox_spec(&template, &origin.claim.request.pool)
        };
        let proof = super::runtime_upgrade::RuntimeUpgradeProof::from_member(member, origin)?;
        if let Some(proof) = &proof {
            super::runtime_upgrade::replace_image(&mut desired, proof.image())?;
        }
        let allow_empty_init = super::runtime::member_resumed_native_vct(member, origin);
        // In static-NetPol mode, pre-v2 paused Sandboxes still carry the legacy
        // template-ref-hash label until their first Op 7 Revive re-stamps cma.io/netpol-profile.
        let matches_desired =
            if matches_member_spec(&member.data["spec"], &desired, allow_empty_init) {
                true
            } else if self.static_network_policy_mode
                && origin.claim.name
                    == super::home_origin::claim_name(
                        &self.config.deployment,
                        &origin.claim.request.home.sandbox_id,
                        origin.claim.request.runtime_generation,
                    )?
                && origin
                    .claim
                    .request
                    .pool
                    .pod_policy
                    .template_network_policy
                    .is_some()
            {
                let legacy_template =
                    model::template(&original_config, &origin.claim.request.pool.spec)?;
                let mut legacy = model::sandbox_spec(&legacy_template, &origin.claim.request.pool);
                if let Some(proof) = &proof {
                    super::runtime_upgrade::replace_image(&mut legacy, proof.image())?;
                }
                matches_member_spec(&member.data["spec"], &legacy, allow_empty_init)
            } else {
                false
            };
        if matches_desired {
            if member.data["spec"]["podTemplate"]["spec"]
                .get("volumes")
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
            {
                return Err(rejected("native pool member has unadmitted volumes"));
            }
            if origin.claim.request.home.policy.is_native_vct() {
                return Ok(
                    member.annotations().get(NATIVE_HOME_ANNOTATION) == Some(&encode(origin)?)
                );
            }
            return Ok(false);
        }
        if origin.claim.request.home.policy.is_native_vct() {
            // A retained, unconverted home can be held for spec drift. A
            // changed VCT layout or home annotation is an authority refusal.
            let annotation = member.annotations().get(NATIVE_HOME_ANNOTATION) == Some(&encode(origin)?);
            let templates = annotation.then(|| model::contains(
                &member.data["spec"]["volumeClaimTemplates"],
                &desired["volumeClaimTemplates"],
            ));
            let no_volumes = (templates == Some(true)).then(|| {
                member.data["spec"]["podTemplate"]["spec"]
                    .get("volumes")
                    .is_none_or(|volumes| volumes.as_array().is_some_and(Vec::is_empty))
            });
            if legacy_home_drift_allowed(annotation, templates, no_volumes) {
                return Err(cma_sandbox_contract::error::AdapterError::AdmittedSandboxSpecDrift);
            }
            return Err(rejected("native VCT ownership cannot be converted"));
        }
        desired["volumeClaimTemplates"] = json!([]);
        desired["podTemplate"]["spec"]["volumes"] = explicit_volumes(origin)?;
        let matches = allow_converted.then(|| model::contains(&member.data["spec"], &desired));
        let annotation = if matches == Some(true) {
            Some(member.annotations().get(NATIVE_HOME_ANNOTATION) == Some(&encode(origin)?))
        } else {
            None
        };
        if legacy_home_conversion_matches(allow_converted, matches, annotation) {
            Ok(true)
        } else {
            Err(rejected(
                "native pool member differs from its immutable template",
            ))
        }
    }

    // formal: blocked — Verify the retained or controller-owned PVC. | Kubernetes PVC metadata and receipt | Require the exact physical storage, lineage and recorded authority. | agent_sandbox::native::pool::home_tests::adoption_rejects_replaced_or_foreign_physical_resources_and_pvc_policy_drift
    pub(super) fn volume_candidate(
        &self,
        volume: &PersistentVolumeClaim,
        origin: &NativePoolHomeOrigin,
        allow_retained: bool,
    ) -> Result<()> {
        let request = &origin.claim.request.home;
        if request.policy.is_native_vct() {
            return self.validate_native_volume(volume, origin);
        }
        PersistentHomeVolumes::validate_pool_storage(
            &self.config.namespace,
            &self.config.deployment,
            request,
            volume,
        )?;
        if !native_pvc_identity_matches(
            (&volume.name_any(), volume.metadata.uid.as_deref(), volume.metadata.resource_version.as_deref()),
            (&origin.storage_reference()?, &origin.pvc_uid),
            volume.metadata.deletion_timestamp.is_some(),
        ) {
            return Err(rejected("native pool PVC differs from its recorded lineage"));
        }
        if !legacy_home_pvc_lineage_matches(
            (
                volume.annotations().get("cma/pool-seed-uid").map(String::as_str),
                volume.labels().get("cma/pool-config").map(String::as_str),
            ),
            (&request.policy.template_generation, &origin.claim.request.pool.config_sha256[..52]),
        ) {
            return Err(rejected(
                "native pool PVC differs from its recorded lineage",
            ));
        }
        let owners = volume
            .metadata
            .owner_references
            .as_deref()
            .unwrap_or_default();
        if legacy_home_reuse_volume(allow_retained, owners.len()) {
            let receipt = PersistentHomeVolumes::native_home_receipt(
                &self.config.namespace,
                &self.config.deployment,
                request,
                volume,
            )?;
            let same_volume = receipt.storage_generation == origin.pvc_uid;
            let same_record = if same_volume {
                Some(volume.annotations().get(NATIVE_HOME_ANNOTATION) == Some(&encode(origin)?))
            } else {
                None
            };
            if !legacy_home_publication_retained(same_volume, same_record) {
                return Err(rejected("retained native home has another adoption record"));
            }
        } else {
            let owner = owners.first().map(|owner| (
                owner.api_version.as_str(), owner.kind.as_str(), owner.name.as_str(),
                owner.uid.as_str(), owner.controller,
            ));
            if !legacy_home_owned_pvc_allowed(
                native_pvc_owner_matches((owners.len(), owner), origin.claim.sandbox_name.as_deref(), &origin.sandbox_uid),
                volume.annotations().contains_key("cma/home-allocation"),
                volume.labels().contains_key("cma/home-managed-by"),
            ) {
                return Err(rejected(
                    "native pool PVC ownership conflicts with adoption",
                ));
            }
        }
        Ok(())
    }

    /// Rolling-upgrade compatibility: accept a pre-rollout resumed native-VCT
    /// Sandbox that still carries the exact canonical `initialize-home` initContainer
    /// and/or canonical runtime `readinessProbe`.
    // formal: blocked — Rebuild the original compatibility template. | Serde and runtime image rendering | Restore only the canonical initializer or probe and recompute the digest. | agent_sandbox::native::pool::native_home_tests::resumed_native_vct_rolling_upgrade_accepts_canonical_init_and_rejects_drift
    pub(crate) fn legacy_init_containers_desired(
        &self,
        actual: &DynamicObject,
        desired: &DynamicObject,
    ) -> Result<Option<DynamicObject>> {
        let Some(encoded) = desired.annotations().get(NATIVE_HOME_ANNOTATION) else {
            return Ok(None);
        };
        let desired_empty = desired
            .data
            .pointer("/spec/podTemplate/spec/initContainers")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty);
        let actual_non_empty = actual
            .data
            .pointer("/spec/podTemplate/spec/initContainers")
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty());
        let (needs_legacy_init, needs_legacy_probe) = legacy_home_template_edits(
            (desired_empty, actual_non_empty),
            (has_readiness_probe(&desired.data["spec"]), has_readiness_probe(&actual.data["spec"])),
        );
        if !needs_legacy_init && !needs_legacy_probe {
            return Ok(None);
        }
        let origin: NativePoolHomeOrigin =
            serde_json::from_str(encoded).map_err(|_| rejected("invalid native runtime origin"))?;
        if !origin.claim.request.home.policy.is_native_vct() {
            return Ok(None);
        }
        let original_config = model::binding_config(&self.config, &origin.claim.request.pool);
        let mut template_spec = if self.static_network_policy_mode {
            let template = model::template_v2(&original_config, &origin.claim.request.pool.spec)?;
            model::sandbox_spec_v2(&template)
        } else {
            let template = model::template(&original_config, &origin.claim.request.pool.spec)?;
            model::sandbox_spec(&template, &origin.claim.request.pool)
        };
        if let Some(proof) =
            super::runtime_upgrade::RuntimeUpgradeProof::from_member(actual, &origin)?
        {
            super::runtime_upgrade::replace_image(&mut template_spec, proof.image())?;
        }
        let mut legacy = desired.clone();
        if needs_legacy_init {
            legacy.data["spec"]["podTemplate"]["spec"]["initContainers"] =
                template_spec["podTemplate"]["spec"]["initContainers"].clone();
        }
        if needs_legacy_probe {
            // Restore the full canonical container entry so field order matches pre-rollout digests.
            legacy.data["spec"]["podTemplate"]["spec"]["containers"] =
                template_spec["podTemplate"]["spec"]["containers"].clone();
        }
        let digest = super::super::model::spec_digest(&legacy.data["spec"])?;
        legacy
            .annotations_mut()
            .insert(super::super::SPEC_ANNOTATION.into(), digest);
        Ok(Some(legacy))
    }
}

// formal: blocked — Render the original explicit PVC mount. | Serde JSON and typed storage reference | Keep the recorded storage name and read-write mount. | agent_sandbox::native::pool::home_tests::adoption_preserves_member_and_volume_uids_and_waits_for_controller_before_detaching_disk
pub(super) fn explicit_volumes(origin: &NativePoolHomeOrigin) -> Result<Value> {
    Ok(
        json!([{"name":"home","persistentVolumeClaim":{"claimName":origin.storage_reference()?,"readOnly":false}}]),
    )
}

// formal: blocked — Encode the original Home authority. | Serde JSON | Preserve the exact adoption annotation and encoding refusal. | agent_sandbox::native::pool::home_tests::adoption_recovers_lost_claim_sandbox_and_pvc_patch_responses_without_replacing_storage
fn encode(origin: &NativePoolHomeOrigin) -> Result<String> {
    serde_json::to_string(origin).map_err(|_| rejected("invalid native home adoption record"))
}
