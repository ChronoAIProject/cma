//! Bounded image-transition evidence on the original native Sandbox only.
use super::{rejected, NativePoolHomeOrigin, Result};
use crate::{provider_model::ProviderSandboxRequest, provider_request_digest, HomeVolumeAttachment};
use crate::native_runtime_upgrade_policy::{
    retired_policy_candidate, runtime_upgrade_annotation_fits, runtime_upgrade_envelope_matches,
    runtime_upgrade_lineage_matches, runtime_upgrade_operation_fits,
    runtime_upgrade_readback_matches, runtime_upgrade_request_check,
    stopped_historical_evidence_matches, stopped_historical_request_matches,
    RuntimeUpgradeRequestCheck, RETAINED_CONTRACT_VERSION,
};
use kube::{api::DynamicObject, ResourceExt};
use serde::{Deserialize, Serialize};

pub(crate) const UPGRADE_ANNOTATION: &str = "cma/native-runtime-upgrade";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetainedStartupPolicyProof {
    pub operation_id: String,
    pub predecessor_resource_version: String,
    pub journal_recovery: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuntimeUpgradeProof {
    version: u8,
    origin_sha256: String,
    previous_image: String,
    previous_generation: u64,
    previous_request_sha256: String,
    image: String,
    generation: u64,
    request_sha256: String,
    previous_proof_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retained_policy: Option<RetainedStartupPolicyProof>,
}

impl RuntimeUpgradeProof {
    pub(crate) fn create(
        origin: &NativePoolHomeOrigin,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        prior: Option<&Self>,
        retained_policy: Option<RetainedStartupPolicyProof>,
    ) -> Result<Self> {
        let proof = Self {
            version: if retained_policy.is_some() {
                RETAINED_CONTRACT_VERSION
            } else {
                1
            },
            origin_sha256: provider_request_digest(origin)?,
            previous_image: previous.image.uri.clone(),
            previous_generation: crate::hosted_deployment::provider_request_identity(previous)?.generation,
            previous_request_sha256: provider_request_digest(previous)?,
            image: next.image.uri.clone(),
            generation: crate::hosted_deployment::provider_request_identity(next)?.generation,
            request_sha256: provider_request_digest(next)?,
            previous_proof_sha256: prior.map(provider_request_digest).transpose()?,
            retained_policy,
        };
        proof.validate(origin)?;
        proof.validate_request(next)?;
        Ok(proof)
    }

    // formal: blocked — Decode the bounded upgrade annotation and qualify the original member readback. | Kubernetes annotations, Serde and the retained origin and image codecs | Compare the original UID, generation and image, and require the exact request digest at the upgrade generation. | agent_sandbox::pool::native_home_tests::resume_read_tests::upgrade_tests::native_upgrade_readback_requires_the_exact_member_and_upgrade_generation
    pub(crate) fn from_member(
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
    ) -> Result<Option<Self>> {
        let Some(encoded) = member.annotations().get(UPGRADE_ANNOTATION) else {
            return Ok(None);
        };
        if !runtime_upgrade_annotation_fits(encoded.as_bytes()) {
            return Err(rejected("native runtime upgrade proof exceeds its bound"));
        }
        let proof: Self = serde_json::from_str(encoded)
            .map_err(|_| rejected("native runtime upgrade proof is invalid"))?;
        proof.validate(origin)?;
        let generation = member
            .annotations()
            .get("cma/runtime-generation")
            .and_then(|g| g.parse::<u64>().ok())
            .ok_or_else(|| rejected("native runtime upgrade generation is absent"))?;
        let annotations = member.annotations();
        let image_digest = crate::hosted_deployment::image_sha256(&proof.image);
        if !runtime_upgrade_readback_matches(
            (
                member.metadata.uid.as_deref(),
                generation,
                annotations.get("cma/image-sha256").map(String::as_str),
                annotations
                    .get(super::RUNTIME_REQUEST_ANNOTATION)
                    .map(String::as_str),
            ),
            (
                &origin.sandbox_uid,
                proof.generation,
                &image_digest,
                &proof.request_sha256,
            ),
        ) {
            return Err(rejected(
                "native runtime upgrade proof differs from current authority",
            ));
        }
        Ok(Some(proof))
    }

    // formal: blocked — Qualify both retained images before checking the original lineage. | Layer 3 image codec, provider origin digest and Runtime Wire text/digest validation | Keep the envelope refusal before the fallible origin digest and qualify each original digest, generation and prior image. | agent_sandbox::pool::native_home_tests::resume_read_tests::upgrade_tests::native_upgrade_readback_rejects_lineage_changes
    fn validate(&self, origin: &NativePoolHomeOrigin) -> Result<()> {
        use cma_runtime_wire::provider_finality::{digest, identifier};

        crate::hosted_deployment::validate_runtime_image(&self.image)?;
        crate::hosted_deployment::validate_runtime_image(&self.previous_image)?;
        let refuse = || rejected("native runtime upgrade proof changed its original lineage");
        let predecessor_version = self
            .retained_policy
            .as_ref()
            .map(|policy| policy.predecessor_resource_version.as_str());
        if !runtime_upgrade_envelope_matches(
            self.version,
            predecessor_version,
            origin.claim.request.home.policy.is_native_vct(),
        ) {
            return Err(refuse());
        }
        if let Some(policy) = &self.retained_policy {
            if !runtime_upgrade_operation_fits(policy.operation_id.as_bytes()) {
                return Err(refuse());
            }
            if !identifier(&policy.operation_id) {
                return Err(refuse());
            }
        }
        let original_digest = provider_request_digest(origin)?;
        if !runtime_upgrade_lineage_matches(
            (&self.origin_sha256, &original_digest),
            (
                origin.claim.request.runtime_generation,
                self.previous_generation,
                self.generation,
            ),
            (
                digest(&self.previous_request_sha256),
                digest(&self.request_sha256),
            ),
            (
                self.previous_proof_sha256.as_deref().map(digest),
                &self.previous_image,
                &origin.claim.request.pool.spec.image.uri,
            ),
        ) {
            return Err(refuse());
        }
        Ok(())
    }

    // formal: blocked — Qualify the actual provider request against the retained upgrade. | Layer 3 request identity and provider digest | Route the original image, generation, contract and journal setting through the upgrade rule. Compare the request digest only at the retained generation. | agent_sandbox::pool::native_home_tests::resume_read_tests::upgrade_tests::native_upgrade_request_rechecks_only_the_exact_generation_digest
    pub(crate) fn validate_request(&self, request: &ProviderSandboxRequest) -> Result<()> {
        let identity = crate::hosted_deployment::provider_request_identity(request)?;
        let observed = (
            request.image.uri.as_str(),
            identity.generation,
            identity.runtime_contract.as_str(),
            request
                .env
                .get(crate::hosted_deployment_request::JOURNAL_RECOVERY)
                .map(String::as_str),
        );
        let retained = (
            self.image.as_str(),
            self.generation,
            self.version,
            self.retained_policy
                .as_ref()
                .map(|policy| policy.journal_recovery),
        );
        let check =
            runtime_upgrade_request_check(observed, retained, cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION);
        match check {
            RuntimeUpgradeRequestCheck::Refuse => {}
            RuntimeUpgradeRequestCheck::CompareOriginalRequest => {
                if provider_request_digest(request)? == self.request_sha256 {
                    return Ok(());
                }
            }
            RuntimeUpgradeRequestCheck::AcceptLaterGeneration => return Ok(()),
        }
        Err(rejected(
            "runtime request differs from its explicit image upgrade",
        ))
    }

    pub(crate) fn retained_policy(&self) -> Option<&RetainedStartupPolicyProof> {
        self.retained_policy.as_ref()
    }

    pub(crate) fn is_transition(
        &self,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
    ) -> Result<bool> {
        Ok(
            self.previous_request_sha256 == provider_request_digest(previous)?
                && self.request_sha256 == provider_request_digest(next)?,
        )
    }

    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|_| rejected("invalid native runtime upgrade proof"))
    }

    pub(crate) fn image(&self) -> &str {
        &self.image
    }
}

/// Preserve the original template hashes, immutable VCT and all policy fields.
pub(crate) fn replace_image(spec: &mut serde_json::Value, image: &str) -> Result<()> {
    let containers = spec["podTemplate"]["spec"]["containers"]
        .as_array_mut()
        .ok_or_else(|| rejected("native runtime template has no image slot"))?;
    let runtime = containers
        .iter_mut()
        .find(|c| c["name"] == "runtime")
        .ok_or_else(|| rejected("native runtime template image slot changed"))?;
    runtime["image"] = serde_json::json!(image);

    let init_containers = spec["podTemplate"]["spec"]["initContainers"]
        .as_array_mut()
        .ok_or_else(|| rejected("native runtime template has no image slot"))?;
    if !init_containers.is_empty() {
        let init = init_containers
            .iter_mut()
            .find(|c| c["name"] == "initialize-home")
            .ok_or_else(|| rejected("native runtime template image slot changed"))?;
        init["image"] = serde_json::json!(image);
    }
    Ok(())
}

impl super::AgentSandboxPools {
    // formal: blocked — Render the original stopped member from its verified request. | Layer 3 request fingerprint, Home identity and Kubernetes template codecs | Preserve the current-contract route and the historical request, Home and image refusal order. | agent_sandbox::pool::native_home_tests::resume_read_tests::retained_policy_upgrade_tests::historical_stopped_render_requires_both_original_digests
    pub(crate) fn runtime_desired_for_stopped_member(
        &self,
        origin: &NativePoolHomeOrigin,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
        name: &str,
        member: &DynamicObject,
    ) -> Result<DynamicObject> {
        let normalized = crate::agent_sandbox::native::pool_runtime::native_member_request(request)?;
        let request: &ProviderSandboxRequest = &normalized;
        let identity = crate::hosted_deployment::provider_request_identity(request)?;
        if identity.runtime_contract == cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION {
            return self.runtime_desired_for_member(origin, home, request, name, member);
        }

        // The caller has proved the original Claim, member and PVC. Check the
        // recorded historical request before allowing that member to be replaced.
        let digest = provider_request_digest(request)?;
        let mut unfingerprinted = request.clone();
        unfingerprinted.metadata.remove("cma/spec-sha256");
        let refuse = || rejected("stopped Sandbox historical request changed");
        if !stopped_historical_request_matches(
            (
                &identity.runtime_contract,
                &identity.sandbox_id,
                identity.generation,
            ),
            (
                &home.request.sandbox_id,
                origin.claim.request.runtime_generation,
            ),
        ) {
            return Err(refuse());
        }
        if request.metadata.get("cma/home-identity") != Some(&home.identity()?) {
            return Err(refuse());
        }
        let fingerprint = crate::hosted_deployment::provider_request_fingerprint(&unfingerprinted)?;
        let member_digest = member
            .annotations()
            .get(super::RUNTIME_REQUEST_ANNOTATION)
            .map(String::as_str);
        if !stopped_historical_evidence_matches(
            (&fingerprint, member_digest),
            (&identity.spec_fingerprint, &digest),
        ) {
            return Err(refuse());
        }
        let proof = RuntimeUpgradeProof::from_member(member, origin)?;
        let pool = &origin.claim.request.pool;
        let pool_config = super::model::binding_config(&self.config, pool);
        let mut spec = if self.static_network_policy_mode {
            let template = super::model::template_v2(&pool_config, &pool.spec)?;
            super::model::sandbox_spec_v2(&template)
        } else {
            let template = super::model::template(&pool_config, &pool.spec)?;
            super::model::sandbox_spec(&template, pool)
        };
        if super::runtime::is_resumed_native_vct_generation(origin, identity.generation) {
            if member
                .data
                .pointer("/spec/podTemplate/spec/initContainers")
                .and_then(serde_json::Value::as_array)
                .is_none_or(Vec::is_empty)
            {
                spec["podTemplate"]["spec"]["initContainers"] = serde_json::json!([]);
            }
            if member
                .data
                .pointer("/spec/podTemplate/spec/containers/0/readinessProbe")
                .is_none_or(serde_json::Value::is_null)
            {
                super::runtime::strip_readiness_probe(&mut spec);
            }
        }
        let image = if let Some(proof) = &proof {
            proof.validate_request(request)?;
            replace_image(&mut spec, proof.image())?;
            proof.image()
        } else {
            &pool.spec.image.uri
        };
        if request.image.uri != image {
            return Err(rejected("stopped Sandbox historical image changed"));
        }
        spec["operatingMode"] = serde_json::json!("Running");
        let mut desired = member.clone();
        desired.data["spec"] = spec;
        desired.metadata.annotations = Some(request.metadata.clone());
        let annotations = desired
            .metadata
            .annotations
            .as_mut()
            .expect("request annotations");
        annotations.insert(super::RUNTIME_REQUEST_ANNOTATION.into(), digest);
        annotations.insert(
            super::NATIVE_HOME_ANNOTATION.into(),
            serde_json::to_string(origin).map_err(|_| rejected("invalid native home origin"))?,
        );
        annotations.insert(
            super::super::SPEC_ANNOTATION.into(),
            provider_request_digest(&desired.data["spec"])?,
        );
        if let Some(proof) = proof {
            annotations.insert(UPGRADE_ANNOTATION.into(), proof.encode()?);
        }
        if let Some(placement) =
            super::super::resume_placement::Placement::from_member(member, origin)?
        {
            if let Some(placement) = placement.for_request(request)? {
                placement.apply(&mut desired)?;
            }
        }
        Ok(desired)
    }

    /// An upgraded, still-owned native member carries its complete immutable Pod
    /// policy in the original home authority. Template-managed networking remains
    /// an external dependency and must never use this retirement exemption.
    // formal: blocked — Check the original provider objects before reusing retired policy. | Kubernetes member ownership and canonical spec comparison | Only eligible native Home networking reaches proof readback. Then require the original member and its spec. | agent_sandbox::pool::native_home_tests::resume_read_tests::upgrade_tests::retired_policy_tests::original_admissions_and_template_network_policy_cannot_use_retirement_exemption
    pub(crate) fn retained_upgrade_policy(
        &self,
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
    ) -> Result<bool> {
        if !retired_policy_candidate(
            origin.claim.request.home.policy.is_native_vct(),
            self.static_network_policy_mode,
            origin
                .claim
                .request
                .pool
                .pod_policy
                .template_network_policy
                .is_some(),
        ) {
            return Ok(false);
        }
        if RuntimeUpgradeProof::from_member(member, origin)?.is_none() {
            return Ok(false);
        }
        self.member_owned(member, &origin.claim)?;
        if !self.member_spec(member, origin, false)? {
            return Err(rejected(
                "upgraded native member lost its original home policy",
            ));
        }
        Ok(true)
    }
}
