use super::pod_policy::policy_digest;
use super::{
    rejected, AgentSandboxConfig, NativePoolClaim, NativePoolPodPolicy, NativePoolSpec, Result,
};
use crate::{HomeVolumeRequest, RuntimeImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
        if &self.claim.request.home != request
            || pool.config_sha256 != config_sha256
            || (self.claim.name != legacy_claim_name && self.claim.name != expected_v2_claim_name)
            || self.claim.resource_version.is_empty()
            || [&self.claim.uid, &self.sandbox_uid, &self.pvc_uid]
                .into_iter()
                .any(|v| !super::super::model::dns_label(v))
            || pool.name != format!("cma-pool-{}", &pool.config_sha256[..48])
            || pool.template_name != format!("cma-template-{}", &pool.config_sha256[..48])
        {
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

pub(super) fn validate_recorded_image(image: &RuntimeImage) -> Result<()> {
    use crate::runtime_bootstrap::{admit_pool_image, RUNTIME_BOOTSTRAP_LABEL};

    let contract = image
        .labels
        .get(crate::RUNTIME_CONTRACT_LABEL)
        .map(String::as_str);
    let bootstrap = image
        .labels
        .get(RUNTIME_BOOTSTRAP_LABEL)
        .map(String::as_str);
    // Old origins are evidence for retained-Home cleanup, never admission for new work.
    match (contract, bootstrap) {
        (Some("3" | "4"), Some("1")) => Ok(()),
        (Some("3"), _) => Err(rejected(
            "recorded image does not support runtime pool assignment",
        )),
        _ => admit_pool_image(image),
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

/// Deterministic Warm Pool v2 `SandboxClaim` resource name (`cma-claim-<48-hex>`).
///
/// The 48-hex suffix is byte-for-byte identical to `WP-0`'s
/// `layer2_core::operation_keys::DeterministicKeyTree::pool_claim_name`
/// (length-framed SHA-256 with domain prefix `b"cma:v2:pool-claim:"`).
pub fn v2_claim_name(deployment: &str, sandbox_id: &str, generation: u64) -> String {
    let generation = generation.to_string();
    let mut digest = Sha256::new();
    digest.update(b"cma:v2:pool-claim:");
    for part in [deployment, sandbox_id, generation.as_str()] {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part.as_bytes());
    }
    let hex = format!("{:x}", digest.finalize());
    format!("cma-claim-{}", &hex[..48])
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
        spec.image.labels.insert(
            crate::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
            "1".into(),
        );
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
    async fn recorded_legacy_claim_replays_without_admitting_a_replacement() {
        for contract in ["3", "4"] {
            verify_recorded_claim(contract).await;
        }
    }

    async fn verify_recorded_claim(contract: &str) {
        let fixture = fixture::Fixture::new().await;
        let config = &fixture.client.config;
        let mut spec = pool_tests::spec();
        spec.image.labels.insert(
            crate::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
            "1".into(),
        );
        spec.image
            .labels
            .insert(crate::RUNTIME_CONTRACT_LABEL.into(), contract.into());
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
