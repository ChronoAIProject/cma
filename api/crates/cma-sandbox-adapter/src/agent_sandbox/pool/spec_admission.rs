//! Runtime image and retained Claim admission for the concrete native pool types.

use cma_runtime_wire::{
    agent_sandbox::{
        model::dns_label,
        network_policy::NativeTemplateNetworkPolicy,
        pool::home_origin::{v2_claim_name, NativePoolHomeOrigin},
    },
    capabilities::{RuntimeContract, RUNTIME_CONTRACT_LABEL},
    home_volume::HomeVolumeRequest,
    provider_finality,
    runtime::RuntimeImage,
    runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL},
    runtime_versions::{RUNTIME_BOOTSTRAP_VERSION_LABEL, RUNTIME_HOME_LAYOUT_VERSION},
};
use cma_sandbox_contract::error::{AdapterError, Result};

use crate::agent_sandbox::pool::{
    claim_admission::{pool_claim_authority_allowed, PoolClaimAuthority},
    home_origin_policy::{
        home_origin_authority_matches, home_origin_coordinates_match, HomeOriginCoordinates,
    },
    management_plan_policy::{
        current_pool_assignment_label_matches, pool_spec_bytes_fit, pool_spec_fields_allowed,
        pool_spec_layout_allowed, recorded_pool_image_admission, PoolSpecFields,
        RecordedPoolImageAdmission,
    },
    management_selection::pool_selection_canary_allowed,
    model_records::{
        NativePoolBinding, NativePoolClaimAdmission, NativePoolClaimRequest, NativePoolSpec,
    },
    pod_policy::policy_digest,
};

type ClaimRequest = NativePoolClaimRequest<NativePoolSpec, NativeTemplateNetworkPolicy>;

/// Validates the retained pool specification with its original Runtime admission.
pub trait NativePoolSpecValidation {
    fn validate(&self) -> Result<()>;

    #[doc(hidden)]
    fn validate_with(&self, admit_image: fn(&RuntimeImage) -> Result<()>) -> Result<()>;
}

impl NativePoolSpecValidation for NativePoolSpec {
    // formal: no decision — Call validation with the configured current Runtime admission.
    fn validate(&self) -> Result<()> {
        self.validate_with(admit_pool_image)
    }

    // formal: blocked — Validate the original pool spec in refusal order. | Runtime and Home policy validation, Serde encoding and Rust URI splitting | Forward the original Home and label observations, serialized byte count and raw image and storage fields to their checked rules. | agent_sandbox::pool::tests::pool_spec_refuses_invalid_inputs_in_the_original_order
    fn validate_with(&self, admit_image: fn(&RuntimeImage) -> Result<()>) -> Result<()> {
        admit_image(&self.image)?;
        self.home.validate()?;
        if !pool_selection_canary_allowed(
            self.cold_canary,
            self.home.is_native_vct(),
            self.home.mounts_full_home(),
        ) {
            return Err(rejected(
                "runtime canary pools require native full-home allocation",
            ));
        }
        if !pool_spec_layout_allowed(
            self.home.mounts_full_home(),
            self.image
                .labels
                .get(RUNTIME_HOME_LAYOUT_LABEL)
                .map(String::as_str),
            RUNTIME_HOME_LAYOUT_VERSION,
        ) {
            return Err(rejected("image does not support full /home initialization"));
        }
        let encoded_bytes = serde_json::to_vec(self)
            .map_err(|_| rejected("invalid native pool configuration"))?
            .len();
        if !pool_spec_bytes_fit(encoded_bytes) {
            return Err(rejected("native pool configuration exceeds its bound"));
        }
        let Some((name, digest)) = self.image.uri.rsplit_once("@sha256:") else {
            return Err(rejected("pool image must be pinned by digest"));
        };
        if !pool_spec_fields_allowed(PoolSpecFields {
            uri: &self.image.uri,
            repository: name,
            digest_valid: provider_finality::digest(digest),
            cpu_millis: self.cpu_millis,
            memory_mib: self.memory_mib,
            storage_class_valid: dns_label(&self.home.storage_class),
            native_home: self.home.is_native_vct(),
            seed_name_valid: dns_label(&self.home.template_name),
        }) {
            return Err(rejected("invalid native warm pool configuration"));
        }
        Ok(())
    }
}

impl NativePoolClaimAdmission<NativeTemplateNetworkPolicy> for NativePoolSpec {
    type Error = AdapterError;

    // formal: blocked — Qualify the retained spec, optional typed policy and Home request before checking Claim authority. | Existing Runtime, typed policy and Home validation | Apply the original first refusal before the checked authority predicate reads the actual retained fields. | agent_sandbox::pool::tests::retained_claim_admission_checks_each_pull_secret
    fn validate_claim(
        binding: &NativePoolBinding<Self, NativeTemplateNetworkPolicy>,
        home: &HomeVolumeRequest,
        runtime_generation: u64,
    ) -> Result<()> {
        binding.spec.validate_with(validate_recorded_image)?;
        if let Some(policy) = &binding.pod_policy.template_network_policy {
            policy.validate()?;
        }
        home.validate()?;
        let pull_secrets: Vec<&str> = binding
            .pod_policy
            .image_pull_secrets
            .iter()
            .map(String::as_str)
            .collect();
        if !pool_claim_authority_allowed(PoolClaimAuthority {
            runtime_generation,
            home_matches: home.policy == binding.spec.home,
            digest_valid: provider_finality::digest(&binding.config_sha256),
            service_account: &binding.pod_policy.service_account,
            runtime_class: binding.pod_policy.runtime_class.as_deref(),
            pull_secrets: &pull_secrets,
            pool_name: &binding.name,
            pool_uid: &binding.uid,
            template_name: &binding.template_name,
            template_uid: &binding.template_uid,
        }) {
            return Err(rejected("invalid native pool claim authority"));
        }
        Ok(())
    }

    // formal: no decision — Pass the original native allocation and scope to the same provider validator.
    fn validate_home_origin(
        origin: &NativePoolHomeOrigin<ClaimRequest>,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<()> {
        validate_native_home_origin(origin, namespace, controller, request)
    }
}

// formal: blocked — Check the retained provider Home against its original allocation. | Layer 3 typed Home request, recorded digests and Runtime Wire DNS labels | Produce both exact Claim names before applying all coordinate and authority checks. | agent_sandbox::pool::home_origin::tests::native_origin_requires_original_coordinates_and_every_valid_uid
pub fn validate_native_home_origin(
    origin: &NativePoolHomeOrigin<ClaimRequest>,
    namespace: &str,
    controller: &str,
    request: &HomeVolumeRequest,
) -> Result<()> {
    origin.claim.request.validate()?;
    let pool = &origin.claim.request.pool;
    let config_sha256 = policy_digest(namespace, controller, &pool.pod_policy, &pool.spec)?;
    let legacy_claim_name = claim_name(
        controller,
        &request.sandbox_id,
        origin.claim.request.runtime_generation,
    )?;
    let expected_v2_claim_name = v2_claim_name(
        controller,
        &request.sandbox_id,
        origin.claim.request.runtime_generation,
    );
    let coordinates = HomeOriginCoordinates {
        claim_name: &origin.claim.name,
        resource_version: &origin.claim.resource_version,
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
    if !home_origin_authority_matches(
        &origin.claim.request.home == request,
        coordinates_match,
        dns_label(&origin.claim.uid),
        dns_label(&origin.sandbox_uid),
        dns_label(&origin.pvc_uid),
    ) {
        return Err(rejected("native home origin does not match its allocation"));
    }
    origin.storage_reference()?;
    Ok(())
}

// formal: blocked — Render the original legacy Claim name from its provider identity. | Serde digest and fixed hexadecimal prefix | Preserve the existing provider digest and 48-character slice. | agent_sandbox::pool::home_origin::tests::native_origin_requires_original_coordinates_and_every_valid_uid
pub fn claim_name(controller: &str, sandbox_id: &str, generation: u64) -> Result<String> {
    let digest = provider_finality::provider_request_digest(&(controller, sandbox_id, generation))?;
    Ok(format!("cma-claim-{}", &digest[..48]))
}

// formal: blocked — Admit an original recorded image through the checked label route. | Runtime contract admission and image manifest labels | Read the raw original contract and bootstrap labels, preserve historical refusal, and invoke the current contract when required. | agent_sandbox::pool::home_origin::tests::recorded_contract_three_requires_original_bootstrap_and_full_home_layout
pub fn validate_recorded_image(image: &RuntimeImage) -> Result<()> {
    match recorded_pool_image_admission(
        image.labels.get(RUNTIME_CONTRACT_LABEL).map(String::as_str),
        image
            .labels
            .get(RUNTIME_BOOTSTRAP_LABEL)
            .map(String::as_str),
    ) {
        RecordedPoolImageAdmission::CheckCurrent => admit_pool_image(image),
        RecordedPoolImageAdmission::AcceptHistorical => Ok(()),
        RecordedPoolImageAdmission::RefuseHistorical => Err(rejected(
            "recorded image does not support runtime pool assignment",
        )),
    }
}

/// Pool templates require explicit assignment support in addition to the runtime contract.
// formal: blocked — Admit the current Runtime contract before checking its actual assignment label. | RuntimeContract admission and manifest-label lookup | Preserve the Runtime refusal, then require the exact current assignment label. | runtime_bootstrap::tests::pool_images_must_explicitly_support_both_runtime_and_assignment_contracts
pub fn admit_pool_image(image: &RuntimeImage) -> Result<()> {
    RuntimeContract::admit(&image.uri, &image.labels)?;
    let assignment = image
        .labels
        .get(RUNTIME_BOOTSTRAP_LABEL)
        .map(String::as_str);
    if !current_pool_assignment_label_matches(assignment, RUNTIME_BOOTSTRAP_VERSION_LABEL) {
        return Err(AdapterError::Rejected(
            "image does not support runtime pool assignment".into(),
        ));
    }
    Ok(())
}

// formal: no decision — Keep the original refusal text in the canonical error.
fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}
