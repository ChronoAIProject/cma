use super::NativePoolSpecValidation;
use crate::native_pool_pod_policy::policy_digest;
use crate::native_home_origin_policy::{
    home_origin_authority_matches, home_origin_coordinates_match, HomeOriginCoordinates,
};
use super::{
    rejected, AgentSandboxConfig, NativePoolClaim, NativePoolPodPolicy, NativePoolSpec, Result,
};
use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_runtime_wire::{home_volume::HomeVolumeRequest, runtime::RuntimeImage};
pub use cma_runtime_wire::agent_sandbox::pool::home_origin::v2_claim_name;
use serde::{Deserialize, Serialize};

/// Physical identities frozen on the Claim and Sandbox before runtime admission.
/// Legacy adoption also records this on the detached PVC; native VCT homes keep
/// the controller owner chain and persist this authority in the home receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolHomeOrigin {
    pub claim: NativePoolClaim,
    pub sandbox_uid: String,
    pub pvc_uid: String,
}

impl NativePoolHomeOrigin {
    /// Assemble the recorded identities for an already verified native home.
    // formal: no decision — Store the supplied Claim, Sandbox identity and storage identity.
    pub fn new(claim: NativePoolClaim, sandbox_identity: String, storage_identity: String) -> Self {
        Self {
            claim,
            sandbox_uid: sandbox_identity,
            pvc_uid: storage_identity,
        }
    }

    // formal: blocked — Check the retained provider Home against its original allocation. | Layer 3 typed Home request, recorded digests and Runtime Wire DNS labels | Produce both exact Claim names before applying all coordinate and authority checks. | agent_sandbox::pool::home_origin::tests::native_origin_requires_original_coordinates_and_every_valid_uid
    pub fn validate_for(
        &self,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<()> {
        self.claim.request.validate()?;
        let pool = &self.claim.request.pool;
        let config_sha256 = policy_digest(namespace, controller, &pool.pod_policy, &pool.spec)?;
        let legacy_claim_name = claim_name(
            controller,
            &request.sandbox_id,
            self.claim.request.runtime_generation,
        )?;
        let expected_v2_claim_name = v2_claim_name(
            controller,
            &request.sandbox_id,
            self.claim.request.runtime_generation,
        );
        let coordinates = HomeOriginCoordinates {
            claim_name: &self.claim.name,
            resource_version: &self.claim.resource_version,
            pool_digest: &pool.config_sha256,
            pool_name: &pool.name,
            template_name: &pool.template_name,
        };
        let pool_name = format!("cma-pool-{}", &config_sha256[..48]);
        let template_name = format!("cma-template-{}", &config_sha256[..48]);
        let coordinates_match = home_origin_coordinates_match(
            &coordinates,
            (
                &legacy_claim_name,
                &expected_v2_claim_name,
                &config_sha256,
                &pool_name,
                &template_name,
            ),
        );
        use super::super::model::dns_label;
        if !home_origin_authority_matches(
            &self.claim.request.home == request,
            coordinates_match,
            dns_label(&self.claim.uid),
            dns_label(&self.sandbox_uid),
            dns_label(&self.pvc_uid),
        ) {
            return Err(rejected("native home origin does not match its allocation"));
        }
        self.storage_reference()?;
        Ok(())
    }

    pub fn storage_reference(&self) -> Result<String> {
        let name = self
            .claim
            .sandbox_name
            .as_deref()
            .filter(|name| super::super::model::dns_label(name))
            .ok_or_else(|| rejected("native home has no assigned Sandbox"))?;
        Ok(format!("home-{name}"))
    }
}

// formal: blocked — Admit an original recorded image through the checked label route. | Runtime contract admission and image manifest labels | Read the raw original contract and bootstrap labels, preserve historical refusal, and invoke the current contract when required. | agent_sandbox::pool::home_origin::tests::recorded_contract_three_requires_original_bootstrap_and_full_home_layout
pub(super) fn validate_recorded_image(image: &RuntimeImage) -> Result<()> {
    use crate::runtime_bootstrap::admit_pool_image;
    use cma_runtime_wire::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL;
    use crate::management_plan_policy::{
        recorded_pool_image_admission, RecordedPoolImageAdmission,
    };

    match recorded_pool_image_admission(
        image
            .labels
            .get(crate::RUNTIME_CONTRACT_LABEL)
            .map(String::as_str),
        image.labels.get(RUNTIME_BOOTSTRAP_LABEL).map(String::as_str),
    ) {
        RecordedPoolImageAdmission::CheckCurrent => admit_pool_image(image),
        RecordedPoolImageAdmission::AcceptHistorical => Ok(()),
        RecordedPoolImageAdmission::RefuseHistorical => Err(rejected(
            "recorded image does not support runtime pool assignment",
        )),
    }
}

pub(super) fn digest(config: &AgentSandboxConfig, spec: &NativePoolSpec) -> Result<String> {
    spec.validate()?;
    pool_digest(config, spec)
}

pub(super) fn recorded_digest(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
) -> Result<String> {
    spec.validate_with(validate_recorded_image)?;
    pool_digest(config, spec)
}

fn pool_digest(config: &AgentSandboxConfig, spec: &NativePoolSpec) -> Result<String> {
    config.validate()?;
    policy_digest(
        &config.namespace,
        &config.deployment,
        &NativePoolPodPolicy::from(config),
        spec,
    )
    .map_err(Into::into)
}

pub(super) fn claim_name(controller: &str, sandbox_id: &str, generation: u64) -> Result<String> {
    let digest = provider_request_digest(&(controller, sandbox_id, generation))?;
    Ok(format!("cma-claim-{}", &digest[..48]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{fixture, model, tests as pool_tests};
    use kube::ResourceExt;

    #[test]
    fn native_claim_key_preserves_historical_name_and_generation() {
        use super::super::super::model::{allocation_sandbox_id, dns_label};

        let sandbox_id = allocation_sandbox_id("sbx-sbx_one", "sbx_one").unwrap();
        let name = claim_name("fixture", sandbox_id, 1).unwrap();
        assert!(dns_label(&name));
        assert_eq!(name, claim_name("fixture", "sbx_one", 1).unwrap());
        assert_ne!(name, claim_name("fixture", sandbox_id, 2).unwrap());
        assert!(allocation_sandbox_id("sbx-sbx_other", "sbx_one").is_err());
    }

    #[tokio::test]
    async fn native_origin_requires_original_coordinates_and_every_valid_uid() {
        let fixture = fixture::Fixture::new().await;
        let claim = super::super::home_tests::assigned(&fixture).await;
        let original = NativePoolHomeOrigin::new(claim, "member-uid".into(), "home-uid".into());
        let config = &fixture.client.config;
        let request = &original.claim.request.home;
        original
            .validate_for(&config.namespace, &config.deployment, request)
            .unwrap();

        let mut scoped = original.clone();
        scoped.claim.name = v2_claim_name(
            &config.deployment,
            &request.sandbox_id,
            scoped.claim.request.runtime_generation,
        );
        scoped
            .validate_for(&config.namespace, &config.deployment, request)
            .unwrap();

        for change in [
            "claim name",
            "claim version",
            "pool digest",
            "pool name",
            "template name",
            "claim UID",
            "member UID",
            "PVC UID",
        ] {
            let mut changed = original.clone();
            match change {
                "claim name" => changed.claim.name = "unrelated-claim".into(),
                "claim version" => changed.claim.resource_version.clear(),
                "pool digest" => changed.claim.request.pool.config_sha256 = "0".repeat(64),
                "pool name" => changed.claim.request.pool.name = "other-pool".into(),
                "template name" => {
                    changed.claim.request.pool.template_name = "other-template".into()
                }
                "claim UID" => changed.claim.uid = "bad/uid".into(),
                "member UID" => changed.sandbox_uid = "bad/uid".into(),
                "PVC UID" => changed.pvc_uid = "bad/uid".into(),
                _ => unreachable!(),
            }
            assert!(
                matches!(
                    changed.validate_for(&config.namespace, &config.deployment, request),
                    Err(cma_sandbox_contract::error::AdapterError::Rejected(message))
                        if message == "native home origin does not match its allocation"
                ),
                "{change}"
            );
        }
        let mut another_request = request.clone();
        another_request.volume_id = "different-home".into();
        assert!(matches!(
            original.validate_for(&config.namespace, &config.deployment, &another_request),
            Err(cma_sandbox_contract::error::AdapterError::Rejected(message))
                if message == "native home origin does not match its allocation"
        ));
    }

    #[test]
    fn recorded_contract_three_requires_original_bootstrap_and_full_home_layout() {
        use cma_runtime_wire::runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL};

        let mut spec = pool_tests::spec();
        spec.home.mode = cma_runtime_wire::home_volume::HomeVolumeMode::NativeVctFullHomeV2;
        spec.home.template_name.clear();
        spec.home.template_generation.clear();
        spec.image
            .labels
            .insert(crate::RUNTIME_CONTRACT_LABEL.into(), "3".into());
        spec.image
            .labels
            .insert(RUNTIME_HOME_LAYOUT_LABEL.into(), "2".into());
        spec.validate_with(validate_recorded_image).unwrap();
        let mut wrong_bootstrap = spec.clone();
        wrong_bootstrap
            .image
            .labels
            .insert(RUNTIME_BOOTSTRAP_LABEL.into(), "2".into());
        assert_eq!(
            wrong_bootstrap
                .validate_with(validate_recorded_image)
                .unwrap_err(),
            rejected("recorded image does not support runtime pool assignment")
        );
        let mut missing_contract = spec.clone();
        missing_contract
            .image
            .labels
            .remove(crate::RUNTIME_CONTRACT_LABEL);
        assert_eq!(
            missing_contract.validate_with(validate_recorded_image),
            missing_contract.validate()
        );
        for label in [RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL] {
            let mut invalid = spec.clone();
            invalid.image.labels.remove(label);
            assert!(invalid.validate_with(validate_recorded_image).is_err());
        }
    }

    #[tokio::test]
    async fn recorded_contract_three_claim_replays_without_admitting_a_replacement() {
        let fixture = fixture::Fixture::new().await;
        let config = &fixture.client.config;
        let mut spec = pool_tests::spec();
        spec.image
            .labels
            .insert(crate::RUNTIME_CONTRACT_LABEL.into(), "3".into());
        let policy = NativePoolPodPolicy::from(config);
        let original_digest =
            policy_digest(&config.namespace, &config.deployment, &policy, &spec).unwrap();
        assert!(matches!(
            model::digest(config, &spec),
            Err(cma_sandbox_contract::error::AdapterError::RuntimeContractMismatch(_))
        ));
        let template = model::template(config, &spec).unwrap();
        assert_eq!(
            template
                .data
                .pointer("/spec/podTemplate/spec/containers/0/image")
                .and_then(serde_json::Value::as_str),
            Some(spec.image.uri.as_str())
        );
        assert_eq!(
            template.annotations().get(super::super::DIGEST_ANNOTATION),
            Some(&original_digest)
        );
        let request = pool_tests::request(super::super::NativePoolBinding {
            name: model::pool_name(&original_digest),
            uid: "original-pool".into(),
            template_name: template.name_any(),
            template_uid: "original-template".into(),
            config_sha256: original_digest,
            pod_policy: policy,
            spec,
        });
        assert!(matches!(
            fixture.client.claim(&request).await,
            Err(cma_sandbox_contract::error::AdapterError::RuntimeContractMismatch(_))
        ));

        let mut claim = model::claim(config, &request).unwrap();
        claim.metadata.uid = Some("original-claim".into());
        claim.metadata.resource_version = Some("7".into());
        claim.data["status"] = serde_json::json!({"sandbox":{"name":"original-member"}});
        let recorded = super::super::claims::receipt(&request, &claim).unwrap();
        fixture.state.lock().unwrap().rows.insert(
            format!("{}/sandboxclaims/{}", fixture::prefix(), recorded.name),
            serde_json::to_value(claim).unwrap(),
        );
        let origin = NativePoolHomeOrigin::new(
            recorded.clone(),
            "original-controller".into(),
            "original-pvc".into(),
        );
        origin
            .validate_for(&config.namespace, &config.deployment, &request.home)
            .unwrap();
        assert_eq!(
            fixture.client.observe_claim(&recorded).await.unwrap(),
            recorded
        );
        assert_eq!(fixture.client.claim(&request).await.unwrap(), recorded);
        assert!(fixture
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|(call, _)| call.starts_with("GET ")));
    }

    #[test]
    fn pool_generation_zero_is_omitted_and_higher_generations_get_distinct_valid_digests() {
        let config = super::super::super::tests::config();
        let gen0 = pool_tests::spec();
        assert!(!serde_json::to_string(&gen0)
            .unwrap()
            .contains("\"generation\":"));
        let gen1 = gen0.with_generation(1);
        assert!(gen0.same_logical_shape(&gen1));
        assert!(serde_json::to_string(&gen1)
            .unwrap()
            .contains("\"generation\":1"));
        let d0 = model::digest(&config, &gen0).unwrap();
        let d1 = model::digest(&config, &gen1).unwrap();
        assert_ne!(d0, d1);
        assert!(cma_runtime_wire::provider_finality::digest(&d1));
        assert_ne!(model::pool_name(&d0), model::pool_name(&d1));
        assert_ne!(model::template_name(&d0), model::template_name(&d1));
    }
}
