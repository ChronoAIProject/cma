use super::NativePoolSpecValidation;
use crate::native_pool_pod_policy::policy_digest;
use super::{
    rejected, AgentSandboxConfig, NativePoolClaimRequest, NativePoolPodPolicy, NativePoolSpec, Result,
};
pub use cma_runtime_wire::agent_sandbox::pool::home_origin::v2_claim_name;

pub type NativePoolHomeOrigin =
    cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin<NativePoolClaimRequest>;

pub(super) use crate::native_pool_spec_admission::{
    claim_name, validate_recorded_image,
};

#[cfg(test)]
use crate::native_pool_spec_admission::validate_native_home_origin;

// formal: blocked — Validate the active pool specification before computing its exact digest. | Original specification validation and Wire fingerprint | Preserve the original deployment, namespace and policy digest inputs. | agent_sandbox::native::pool::home_origin::tests::pool_generation_zero_is_omitted_and_higher_generations_get_distinct_valid_digests
pub(super) fn digest(config: &AgentSandboxConfig, spec: &NativePoolSpec) -> Result<String> {
    spec.validate()?;
    pool_digest(config, spec)
}

// formal: blocked — Validate the recorded image and original pool specification before computing its digest. | Original specification validation and Wire fingerprint | Preserve the original deployment, namespace and policy digest inputs. | agent_sandbox::native::pool::home_origin::tests::recorded_contract_three_claim_replays_without_admitting_a_replacement
pub(super) fn recorded_digest(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
) -> Result<String> {
    spec.validate_with(validate_recorded_image)?;
    pool_digest(config, spec)
}

// formal: blocked — Validate the original deployment before hashing the retained policy and pool specification. | Original specification validation and Wire fingerprint | Preserve the original deployment, namespace and policy digest inputs. | agent_sandbox::native::pool::home_origin::tests::pool_generation_zero_is_omitted_and_higher_generations_get_distinct_valid_digests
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
            .insert(cma_runtime_wire::capabilities::RUNTIME_CONTRACT_LABEL.into(), "3".into());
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
            .remove(cma_runtime_wire::capabilities::RUNTIME_CONTRACT_LABEL);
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
            .insert(cma_runtime_wire::capabilities::RUNTIME_CONTRACT_LABEL.into(), "3".into());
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
