//! Bounded image-transition evidence on the original native Sandbox only.
use super::{rejected, NativePoolHomeOrigin, Result};
use crate::{provider::ProviderSandboxRequest, provider_request_digest, HomeVolumeAttachment};
use kube::{api::DynamicObject, ResourceExt};
use serde::{Deserialize, Serialize};

pub(crate) const UPGRADE_ANNOTATION: &str = "cma/native-runtime-upgrade";
const HISTORICAL_POLICY_VERSION: u8 = 2;
const RETAINED_CONTRACT_VERSION: u8 = 3;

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
            previous_generation: crate::hosted::provider_request_identity(previous)?.generation,
            previous_request_sha256: provider_request_digest(previous)?,
            image: next.image.uri.clone(),
            generation: crate::hosted::provider_request_identity(next)?.generation,
            request_sha256: provider_request_digest(next)?,
            previous_proof_sha256: prior.map(provider_request_digest).transpose()?,
            retained_policy,
        };
        proof.validate(origin)?;
        proof.validate_request(next)?;
        Ok(proof)
    }

    pub(crate) fn from_member(
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
    ) -> Result<Option<Self>> {
        let Some(encoded) = member.annotations().get(UPGRADE_ANNOTATION) else {
            return Ok(None);
        };
        if encoded.len() > 8192 {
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
        if member.uid().as_deref() != Some(&origin.sandbox_uid)
            || generation < proof.generation
            || member.annotations().get("cma/image-sha256")
                != Some(&crate::hosted::image_sha256(&proof.image))
            || generation == proof.generation
                && member.annotations().get(super::RUNTIME_REQUEST_ANNOTATION)
                    != Some(&proof.request_sha256)
        {
            return Err(rejected(
                "native runtime upgrade proof differs from current authority",
            ));
        }
        Ok(Some(proof))
    }

    fn validate(&self, origin: &NativePoolHomeOrigin) -> Result<()> {
        let digest = |s: &str| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        };
        crate::hosted::validate_runtime_image(&self.image)?;
        crate::hosted::validate_runtime_image(&self.previous_image)?;
        if !matches!(
            (self.version, &self.retained_policy),
            (1, None)
                | (
                    HISTORICAL_POLICY_VERSION | RETAINED_CONTRACT_VERSION,
                    Some(_)
                )
        ) || self.retained_policy.as_ref().is_some_and(|policy| {
            policy.operation_id.is_empty()
                || policy.operation_id.len() > 128
                || policy.operation_id.trim() != policy.operation_id
                || policy.operation_id.chars().any(char::is_control)
                || policy.predecessor_resource_version.is_empty()
        }) || !origin.claim.request.home.policy.is_native_vct()
            || self.origin_sha256 != provider_request_digest(origin)?
            || self.previous_generation < origin.claim.request.runtime_generation
            || self.generation <= self.previous_generation
            || !digest(&self.previous_request_sha256)
            || !digest(&self.request_sha256)
            || self
                .previous_proof_sha256
                .as_deref()
                .is_some_and(|s| !digest(s))
            || self.previous_proof_sha256.is_none()
                && self.previous_image != origin.claim.request.pool.spec.image.uri
        {
            return Err(rejected(
                "native runtime upgrade proof changed its original lineage",
            ));
        }
        Ok(())
    }

    pub(crate) fn validate_request(&self, request: &ProviderSandboxRequest) -> Result<()> {
        let identity = crate::hosted::provider_request_identity(request)?;
        let generation = identity.generation;
        if request.image.uri != self.image
            || generation < self.generation
            || self.retained_policy.as_ref().is_some_and(|policy| {
                let journal_setting = request
                    .env
                    .get(crate::hosted::JOURNAL_RECOVERY)
                    .map(String::as_str);
                match self.version {
                    HISTORICAL_POLICY_VERSION => {
                        identity.runtime_contract != "3"
                            || journal_setting
                                != Some(if policy.journal_recovery {
                                    "true"
                                } else {
                                    "false"
                                })
                    }
                    RETAINED_CONTRACT_VERSION => {
                        identity.runtime_contract != crate::RUNTIME_CONTRACT_VERSION
                            || journal_setting.is_some()
                    }
                    _ => true,
                }
            })
            || generation == self.generation
                && provider_request_digest(request)? != self.request_sha256
        {
            return Err(rejected(
                "runtime request differs from its explicit image upgrade",
            ));
        }
        Ok(())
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
    pub(crate) fn runtime_desired_for_stopped_member(
        &self,
        origin: &NativePoolHomeOrigin,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
        name: &str,
        member: &DynamicObject,
    ) -> Result<DynamicObject> {
        let normalized = crate::agent_sandbox::pool_runtime::native_member_request(request)?;
        let request: &ProviderSandboxRequest = &normalized;
        let identity = crate::hosted::provider_request_identity(request)?;
        if identity.runtime_contract == crate::RUNTIME_CONTRACT_VERSION {
            return self.runtime_desired_for_member(origin, home, request, name, member);
        }

        // The caller has proved the original Claim, member and PVC. Check the
        // recorded historical request before allowing that member to be replaced.
        let digest = provider_request_digest(request)?;
        let mut unfingerprinted = request.clone();
        unfingerprinted.metadata.remove("cma/spec-sha256");
        if identity.runtime_contract != "3"
            || identity.sandbox_id != home.request.sandbox_id
            || identity.generation < origin.claim.request.runtime_generation
            || request.metadata.get("cma/home-identity") != Some(&home.identity()?)
            || crate::hosted::provider_request_fingerprint(&unfingerprinted)?
                != identity.spec_fingerprint
            || member.annotations().get(super::RUNTIME_REQUEST_ANNOTATION) != Some(&digest)
        {
            return Err(rejected("stopped Sandbox historical request changed"));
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
    pub(crate) fn retained_upgrade_policy(
        &self,
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
    ) -> Result<bool> {
        if !origin.claim.request.home.policy.is_native_vct()
            || (!self.static_network_policy_mode
                && origin
                    .claim
                    .request
                    .pool
                    .pod_policy
                    .template_network_policy
                    .is_some())
            || RuntimeUpgradeProof::from_member(member, origin)?.is_none()
        {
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
