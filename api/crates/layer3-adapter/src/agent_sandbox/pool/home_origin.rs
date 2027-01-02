use super::home_origin_rules::{
    native_home_allocation_matches, ExpectedNativeHome, RetainedNativeHome,
};
use super::pod_policy::policy_digest;
use super::{
    rejected, AgentSandboxConfig, NativePoolClaim, NativePoolPodPolicy, NativePoolSpec, Result,
};
use crate::{HomeVolumeRequest, RuntimeImage};
pub use cma_runtime_wire::agent_sandbox::pool::home_origin::v2_claim_name;
use cma_sandbox_contract::home_receipt::assigned_sandbox_name;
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
    pub fn new(claim: NativePoolClaim, sandbox_identity: String, storage_identity: String) -> Self {
        Self {
            claim,
            sandbox_uid: sandbox_identity,
            pvc_uid: storage_identity,
        }
    }

    // formal: core — Check the exact retained native Home against its original allocation before naming its storage. | agent_sandbox::pool::home_origin_rules::native_home_allocation_matches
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
        let retained = RetainedNativeHome {
            same_home: &self.claim.request.home == request,
            policy_digest: &pool.config_sha256,
            claim_name: &self.claim.name,
            resource_version: &self.claim.resource_version,
            valid_uids: cma_runtime_wire::agent_sandbox::model::dns_label_list(&[
                self.claim.uid.as_str(),
                self.sandbox_uid.as_str(),
                self.pvc_uid.as_str(),
            ]),
            pool_name: &pool.name,
            template_name: &pool.template_name,
        };
        let digest_prefix = &pool.config_sha256[..48];
        let expected = ExpectedNativeHome {
            policy_digest: &config_sha256,
            legacy_claim_name: &legacy_claim_name,
            v2_claim_name: &expected_v2_claim_name,
            pool_name: &format!("cma-pool-{digest_prefix}"),
            template_name: &format!("cma-template-{digest_prefix}"),
        };
        if !native_home_allocation_matches(&retained, &expected) {
            return Err(rejected("native home origin does not match its allocation"));
        }
        self.storage_reference()?;
        Ok(())
    }

    // formal: blocked — Name the storage of an assigned claim. | cross-crate call | Sandbox Contract proves assigned_sandbox_name. This function formats the name and keeps the refusal of an unassigned claim. | agent_sandbox::pool::claim_guard_tests::authority_tests::immediately_ready_authority_records_one_phase
    pub fn storage_reference(&self) -> Result<String> {
        let name = assigned_sandbox_name(self.claim.sandbox_name.as_deref())
            .ok_or_else(|| rejected("native home has no assigned Sandbox"))?;
        Ok(format!("home-{name}"))
    }
}

// formal: no decision — Read the original manifest labels and follow cma_sandbox_adapter::pool_model_admission::recorded_pool_admission.
pub(super) fn validate_recorded_image(image: &RuntimeImage) -> Result<()> {
    use crate::runtime_bootstrap::{admit_pool_image, RUNTIME_BOOTSTRAP_LABEL};
    use cma_sandbox_adapter::pool_model_admission::{
        recorded_pool_admission, RecordedPoolAdmission,
    };

    match recorded_pool_admission(
        image
            .labels
            .get(crate::RUNTIME_CONTRACT_LABEL)
            .map(String::as_str),
        image
            .labels
            .get(RUNTIME_BOOTSTRAP_LABEL)
            .map(String::as_str),
    ) {
        RecordedPoolAdmission::CheckCurrent => admit_pool_image(image),
        RecordedPoolAdmission::Accept => Ok(()),
        RecordedPoolAdmission::Refuse => Err(rejected(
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
}

pub(super) fn claim_name(controller: &str, sandbox_id: &str, generation: u64) -> Result<String> {
    let digest = crate::provider_request_digest(&(controller, sandbox_id, generation))?;
    Ok(format!("cma-claim-{}", &digest[..48]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_sandbox::pool::{fixture, model, tests as pool_tests};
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

    #[test]
    fn recorded_contract_three_requires_original_bootstrap_and_full_home_layout() {
        use crate::runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL};

        let mut spec = pool_tests::spec();
        spec.home.mode = crate::HomeVolumeMode::NativeVctFullHomeV2;
        spec.home.template_name.clear();
        spec.home.template_generation.clear();
        spec.image
            .labels
            .insert(crate::RUNTIME_CONTRACT_LABEL.into(), "3".into());
        spec.image
            .labels
            .insert(RUNTIME_HOME_LAYOUT_LABEL.into(), "2".into());
        spec.validate_with(validate_recorded_image).unwrap();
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
            Err(crate::AdapterError::RuntimeContractMismatch(_))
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
            Err(crate::AdapterError::RuntimeContractMismatch(_))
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
        let config = crate::agent_sandbox::tests::config();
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
        assert!(crate::provider_finality::digest(&d1));
        assert_ne!(model::pool_name(&d0), model::pool_name(&d1));
        assert_ne!(model::template_name(&d0), model::template_name(&d1));
    }
}
