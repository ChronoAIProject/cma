//! CRD-owned homes retain the complete Claim → Sandbox → PVC UID chain.
use super::{
    model, rejected, unavailable, AgentSandboxPools, NativePoolClaim, NativePoolHomeOrigin, Result,
    NATIVE_HOME_ANNOTATION,
};
use super::{HomeVolumeAttachment, HomeVolumeReceipt};
use crate::{
    native_vct_recovery_policy::ready_native_attachment,
    assignment_policy::{assignment_annotations_match, assignment_label_matches},
    native_home_adoption::{
        publish_home_annotation, read_adoption_dependents, read_published_home,
    },
    native_pvc_policy::{
        native_pvc_binding_matches, native_pvc_identity_matches, native_pvc_namespace_matches,
        native_pvc_owner_matches, native_pvc_storage_identity_matches, native_pvc_storage_matches,
    },
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::json;
use std::time::Duration;

struct NativeHomeRead {
    current: NativePoolClaim,
    claim: DynamicObject,
    member: DynamicObject,
    origin: NativePoolHomeOrigin,
}

impl AgentSandboxPools {
    // formal: blocked — Adopt the exact retained native Home and observe freshness after publication. | Kubernetes provider CAS and the original bounded Ready observer | Use the shared policy and Home refusal precedence. Keep Claim publication before member publication and both before the final read. | agent_sandbox::native::pool::native_home_tests::adoption_read_tests::native_adoption_publishes_original_claim_then_member_with_fresh_final_proof
    pub(super) async fn adopt_native_vct(
        &self,
        original: &NativePoolClaim,
    ) -> Result<HomeVolumeAttachment> {
        // Only the read/validation portion may overlap policy. Both must finish
        // before the original ordered, UID/resourceVersion-fenced publications.
        let NativeHomeRead {
            current,
            claim,
            member,
            origin,
        } = crate::native_home_adoption::admit_native_home(
            self.verify_explicit_template_policy(&original.request.pool),
            self.read_native_adoption(original),
            cma_sandbox_contract::error::AdapterError::is_native_pool_binding_hold,
        )
        .await?;
        let name = current
            .sandbox_name
            .as_deref()
            .expect("validated assignment");
        let encoded =
            serde_json::to_string(&origin).map_err(|_| rejected("invalid native VCT authority"))?;
        if let Some(updated) =
            publish_home_annotation(&self.claims, &current.name, &claim, &encoded).await?
        {
            let refuse = || rejected("native claim did not retain original home authority");
            if !assignment_label_matches(
                updated.metadata.uid.as_deref(),
                claim.metadata.uid.as_deref(),
            ) {
                return Err(refuse());
            }
            if !assignment_label_matches(
                updated
                    .annotations()
                    .get(NATIVE_HOME_ANNOTATION)
                    .map(String::as_str),
                Some(&encoded),
            ) {
                return Err(refuse());
            }
        }
        if let Some(updated) =
            publish_home_annotation(&self.members, name, &member, &encoded).await?
        {
            self.member_owned(&updated, &current)?;
            if !assignment_label_matches(
                updated.metadata.uid.as_deref(),
                member.metadata.uid.as_deref(),
            ) {
                return Err(rejected(
                    "native Sandbox did not retain original home authority",
                ));
            }
            if !self.member_spec(&updated, &origin, false)? {
                return Err(rejected(
                    "native Sandbox did not retain original home authority",
                ));
            }
        }
        // Publication acknowledgements remain outside this read-only deadline.
        // Start one phase before its first GET so a slow initial read cannot
        // escape the budget or grant subsequent polling a fresh two seconds.
        let readiness = super::super::NativeReadinessObservation::default();
        let observe = async {
            if let Some(home) = readiness.observe(self.observe_native_home(&origin)).await? {
                return Ok(home);
            }
            if self.config.native_claim_guard_enabled {
                self.wait_native_home(&origin, &readiness).await
            } else {
                tokio::time::timeout(
                    Duration::from_secs(5),
                    self.wait_native_home(&origin, &readiness),
                )
                .await
                .map_err(|_| readiness.timeout())?
            }
        };
        if self.config.native_claim_guard_enabled {
            super::super::claim_guard::bounded("home_authority", &readiness, observe).await
        } else {
            observe.await
        }
    }

    // formal: blocked — Observe the original claim assignment and bind it to the member and storage read. | Layer 3 typed origin, Kubernetes reads and Home attachment | Keep assignment and member qualification ahead of the PVC outcome and compare all original Claim coordinates. | agent_sandbox::native::pool::native_home_tests::adoption_read_tests::native_adoption_member_error_precedes_faster_pvc_failure
    async fn read_native_adoption(&self, original: &NativePoolClaim) -> Result<NativeHomeRead> {
        let (current, claim) = self.observe_claim_resource(original).await?;
        let name = current
            .sandbox_name
            .as_deref()
            .ok_or_else(|| unavailable("native claim has no assigned Sandbox"))?;
        let volume_name = format!("home-{name}");
        // Only validated Claim assignment supplies these names. Retain this
        // Claim's resourceVersion for publication and member-before-PVC errors.
        let (member, volume) =
            read_adoption_dependents(&self.members, &self.volumes, name, &volume_name, |member| {
                self.member_owned(member, &current)
            })
            .await?;
        let origin = if let Some(encoded) = claim.annotations().get(NATIVE_HOME_ANNOTATION) {
            serde_json::from_str::<NativePoolHomeOrigin>(encoded)
                .map_err(|_| rejected("invalid native VCT authority"))?
        } else {
            NativePoolHomeOrigin {
                claim: current.clone(),
                sandbox_uid: member
                    .uid()
                    .ok_or_else(|| rejected("native Sandbox UID missing"))?,
                pvc_uid: volume
                    .uid()
                    .ok_or_else(|| rejected("native PVC UID missing"))?,
            }
        };
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &original.request.home,
        )?;
        if !assignment_annotations_match(
            (
                Some(&origin.claim.uid),
                Some(&origin.claim.name),
                origin.claim.sandbox_name.as_deref(),
            ),
            (
                Some(&current.uid),
                Some(&current.name),
                current.sandbox_name.as_deref(),
            ),
        ) {
            return Err(rejected("native VCT claim authority changed"));
        }
        self.member_spec(&member, &origin, false)?;
        self.validate_native_volume(&volume, &origin)?;
        Ok(NativeHomeRead {
            current,
            claim,
            member,
            origin,
        })
    }

    // formal: blocked — Poll the published authority through the original bounded readiness observer. | Tokio sleep and provider observations | Retain the 250 ms interval and return the first ready attachment without repeating writes. | agent_sandbox::native::pool::native_home_tests::ready_tests::native_home_waits_for_annotation_generation_in_one_adoption_without_replaying_writes
    async fn wait_native_home(
        &self,
        origin: &NativePoolHomeOrigin,
        readiness: &super::super::NativeReadinessObservation,
    ) -> Result<HomeVolumeAttachment> {
        // Only the original published authority may be observed here. Never
        // replay adoption writes or claim allocation while waiting for Ready.
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(home) = readiness.observe(self.observe_native_home(origin)).await? {
                return Ok(home);
            }
        }
    }

    // formal: blocked — Reobserve original Home authority after publication before reporting Ready. | Kubernetes graph reads, typed Home and native readiness | Keep the individual Claim identity, assignment and annotation checks ahead of member and PVC checks. | agent_sandbox::native::pool::native_home_tests::adoption_read_tests::native_adoption_reads_claim_once_then_member_and_pvc_together
    async fn observe_native_home(
        &self,
        origin: &NativePoolHomeOrigin,
    ) -> Result<Option<HomeVolumeAttachment>> {
        let original = &origin.claim;
        let desired = model::claim_for_receipt(&self.config, original)?;
        let name = original
            .sandbox_name
            .as_deref()
            .ok_or_else(|| rejected("native Sandbox missing"))?;
        let storage = origin.storage_reference()?;
        let (member, volume) = read_published_home(
            self.claims.get(&original.name),
            &self.members,
            &self.volumes,
            (name, &storage),
            |claim| {
                super::claims::verify_claim(claim, &desired)?;
                if claim.uid().as_deref() != Some(&original.uid) {
                    return Err(rejected("native claim UID changed"));
                }
                if super::claims::receipt(&original.request, claim)?.sandbox_name
                    != original.sandbox_name
                {
                    return Err(rejected("native claim changed its assigned Sandbox"));
                }
                let encoded = serde_json::to_string(origin)
                    .map_err(|_| rejected("invalid native VCT authority"))?;
                if claim.annotations().get(NATIVE_HOME_ANNOTATION) != Some(&encoded) {
                    return Err(rejected("native claim home authority changed"));
                }
                Ok(())
            },
            |member| {
                self.member_owned(member, original)?;
                if !self.member_spec(member, origin, false)? {
                    return Err(rejected("native Sandbox home authority changed"));
                }
                Ok(())
            },
        )
        .await?;
        let attachment = self.native_attachment(origin, &volume)?;
        // Ready must acknowledge the annotation's current generation before
        // the returned attachment can admit runtime credentials.
        Ok(ready_native_attachment(super::super::model::ready(&member), attachment))
    }

    // formal: blocked — Validate the exact retained Home and observed PVC before building the attachment. | Typed Home receipt and Wire digest | Preserve origin, PVC validation and receipt validation in that order. | agent_sandbox::native::pool::native_home_tests::empty_vct_initializes_root_once_and_adopts_without_seed_or_pvc_writes
    pub(crate) fn native_attachment(
        &self,
        origin: &NativePoolHomeOrigin,
        volume: &PersistentVolumeClaim,
    ) -> Result<HomeVolumeAttachment> {
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &origin.claim.request.home,
        )?;
        self.validate_native_volume(volume, origin)?;
        let request = origin.claim.request.home.clone();
        let receipt = HomeVolumeReceipt {
            native_authority: Some(Box::new(origin.clone())),
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: origin.storage_reference()?,
            storage_generation: origin.pvc_uid.clone(),
        };
        receipt.validate_for(&request)?;
        Ok(HomeVolumeAttachment { request, receipt })
    }

    // formal: blocked — Qualify the actual retained PVC before using or releasing its authority. | Kubernetes typed PVC, quantity encoding and retained Home policy | Preserve early policy, missing spec and storage-name refusals. Qualify original storage and the exact single controller separately. | agent_sandbox::native::pool::native_home_tests::native_pvc_requires_original_storage_and_unique_controller
    pub(crate) fn validate_native_volume(
        &self,
        volume: &PersistentVolumeClaim,
        origin: &NativePoolHomeOrigin,
    ) -> Result<()> {
        let policy = &origin.claim.request.home.policy;
        policy.validate()?;
        let spec = volume
            .spec
            .as_ref()
            .ok_or_else(|| rejected("native PVC has no storage spec"))?;
        let owners = volume
            .metadata
            .owner_references
            .as_deref()
            .unwrap_or_default();
        let expected_resources = serde_json::from_value(
            json!({"requests":{"storage":format!("{}Gi",policy.capacity_gib)}}),
        )
        .map_err(|_| rejected("invalid native capacity"))?;
        let refusal =
            || rejected("native PVC differs from its admitted storage and controller authority");
        if !native_pvc_namespace_matches(
            policy.is_native_vct(),
            volume.metadata.namespace.as_deref(),
            &self.config.namespace,
        ) {
            return Err(refusal());
        }
        let name = origin.storage_reference()?;
        let identity = native_pvc_identity_matches(
            (
                &volume.name_any(),
                volume.metadata.uid.as_deref(),
                volume.metadata.resource_version.as_deref(),
            ),
            (&name, &origin.pvc_uid),
            volume.metadata.deletion_timestamp.is_some(),
        );
        let storage = native_pvc_storage_matches(
            (
                spec.storage_class_name.as_deref() == Some(&policy.storage_class),
                spec.access_modes.as_deref() == Some(&["ReadWriteOncePod".into()]),
                spec.volume_mode.as_deref(),
                spec.resources.as_ref() == Some(&expected_resources),
            ),
            (
                spec.data_source.is_some(),
                spec.data_source_ref.is_some(),
                spec.selector.is_some(),
                spec.volume_attributes_class_name.is_some(),
            ),
        );
        // The prior coordinate and storage checks have the same refusal. Keep
        // label projection lazy, as it reads a prefix of the retained digest.
        if !native_pvc_storage_identity_matches(identity, storage) {
            return Err(refusal());
        }
        let labels = (
            volume.labels().get("cma/pool-config").map(String::as_str)
                == Some(&origin.claim.request.pool.config_sha256[..52]),
            volume
                .annotations()
                .get("cma/home-layout")
                .map(String::as_str)
                == policy.native_layout(),
        );
        let owner = native_pvc_owner_matches(
            (
                owners.len(),
                owners.first().map(|owner| {
                    (
                        owner.api_version.as_str(),
                        owner.kind.as_str(),
                        owner.name.as_str(),
                        owner.uid.as_str(),
                        owner.controller,
                    )
                }),
            ),
            origin.claim.sandbox_name.as_deref(),
            &origin.sandbox_uid,
        );
        if !native_pvc_binding_matches(labels, owner) {
            return Err(refusal());
        }
        Ok(())
    }

    // formal: blocked — Decode and qualify the original Home through the shared native PVC path. | Layer 3 Home origin codec and typed attachment validation | Keep the exact stored origin and verify the original PVC after a controller lookup. | agent_sandbox::native::pool::native_home_tests::native_pvc_requires_original_storage_and_unique_controller
    pub(crate) async fn volume_origin(
        &self,
        volume: &PersistentVolumeClaim,
    ) -> Result<Option<NativePoolHomeOrigin>> {
        crate::native_pvc::volume_origin(
            volume,
            &self.members,
            |encoded| {
                serde_json::from_str(encoded).map_err(|_| rejected("invalid native home origin"))
            },
            |origin, volume| self.native_attachment(origin, volume).map(|_| ()),
        )
        .await
    }
}
