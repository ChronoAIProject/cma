use std::collections::BTreeMap;

use super::deployment::{self, DeploymentRef, DeploymentSpecRef};
use super::deployment_adoption_policy::adopted_image_matches;
#[cfg(test)]
use crate::provider::ProviderImage;
use crate::provider::ProviderSandboxRequest;
use crate::{AdapterError, RuntimeImage, SandboxSpec};
use cma_runtime_wire::{
    capabilities::{AdapterCapabilities, RUNTIME_CONTRACT_LABEL},
    runtime_contract::RuntimeContract,
    runtime_versions::RUNTIME_CONTRACT_VERSION,
};

pub use deployment::CONTROL_PLANE_METADATA;
pub use deployment::SANDBOX_METADATA;
pub use deployment::{image_sha256, scoped_model_base_url, ProviderIdentity};
pub use deployment::{
    MODEL_PROXY_BASE_URL, NYXID_PROXY_BASE_URL, PLACEHOLDER_CREDENTIAL,
    SERVICE_CREDENTIAL_ENVIRONMENT_NAMES,
};
pub use deployment::{
    RUNTIME_CONTRACT_METADATA, RUNTIME_GENERATION_METADATA, RUNTIME_IMAGE_METADATA,
    SPEC_FINGERPRINT_METADATA,
};

/// Deployment-owned hosted runtime configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedDeployment {
    pub image: RuntimeImage,
    pub upstream_base_url: String,
    pub upstream_wire_api: String,
    pub platform_base_url: String,
    pub default_timeout_seconds: Option<u64>,
}

impl Default for HostedDeployment {
    // formal: no decision — Construct the original default deployment fields and runtime label.
    fn default() -> Self {
        Self {
            image: RuntimeImage {
                uri: "cma-runtime:dev".into(),
                labels: BTreeMap::from([(
                    RUNTIME_CONTRACT_LABEL.to_string(),
                    RUNTIME_CONTRACT_VERSION.to_string(),
                )]),
            },
            upstream_base_url: String::new(),
            upstream_wire_api: "responses".into(),
            platform_base_url: String::new(),
            default_timeout_seconds: None,
        }
    }
}

impl HostedDeployment {
    // formal: blocked — Retain the original adopted image and reject any conflicting rendered identity. | Provider rendering and typed runtime adoption | Apply the checked optional expected-image decision to the original and rendered images. | hosted::deployment_bridge::tests::adoption_render_preserves_expected_image_identity
    pub fn render_adoption(
        &self,
        adoption: &crate::RuntimeAdoptionRequest,
        generation: u64,
    ) -> crate::Result<ProviderSandboxRequest> {
        let mut retained = self.clone();
        if let Some(image) = &adoption.expected_image {
            retained.image.uri.clone_from(image);
        }
        let request = retained.render_runtime(&adoption.spec, generation)?;
        if !adopted_image_matches(adoption.expected_image.as_deref(), &request.image.uri) {
            return Err(AdapterError::Rejected(
                "persisted runtime image conflicts with its specification".into(),
            ));
        }
        Ok(request)
    }

    // formal: core — Admit the actual image and label through Runtime Wire. | cma_runtime_wire::runtime_contract::RuntimeContract::admit
    pub fn contract(&self) -> crate::Result<RuntimeContract> {
        RuntimeContract::admit(&self.image.uri, &self.image.labels).map_err(Into::into)
    }

    // formal: blocked — Return the original admitted capability record or the existing default on refusal. | Runtime Wire admission | Preserve the fixed supported capabilities and default refusal description. | hosted::deployment_bridge::tests::adoption_render_preserves_expected_image_identity
    pub fn capabilities(&self) -> AdapterCapabilities {
        self.contract()
            .map(RuntimeContract::capabilities)
            .unwrap_or_default()
    }

    /// Render one provider request without placing any real credential in it.
    // formal: no decision — Render the exact default generation one.
    pub fn render(&self, spec: &SandboxSpec) -> crate::Result<ProviderSandboxRequest> {
        self.render_runtime(spec, 1)
    }

    /// Render one exact non-zero provider runtime generation.
    // formal: blocked — Admit the actual deployment contract before original provider projection and Home rendering. | Runtime Wire admission and provider rendering | Retain the same field references, original journal policy and Home mount effects. | hosted::deployment_bridge::tests::only_explicit_retained_tool_authority_changes_the_runtime_specification
    pub fn render_runtime(
        &self,
        spec: &SandboxSpec,
        generation: u64,
    ) -> crate::Result<ProviderSandboxRequest> {
        self.contract()?;
        DeploymentRef {
            image: &self.image,
            upstream_base_url: &self.upstream_base_url,
            upstream_wire_api: &self.upstream_wire_api,
            platform_base_url: &self.platform_base_url,
            default_timeout_seconds: self.default_timeout_seconds,
        }
        .render_runtime(
            &DeploymentSpecRef {
                sandbox_id: &spec.sandbox_id,
                capacity: &spec.capacity,
                runtime_image: spec.runtime_image.as_ref(),
                environment: &spec.environment,
                reaches: &spec.reaches,
                own_credential: spec.own_credential,
                home_directory: &spec.home_directory,
                supervisor_program: &spec.supervisor_program,
                timeout_seconds: spec.timeout_seconds,
                created_by: spec.created_by.as_ref(),
                has_home_volume: spec.home_volume.is_some(),
                tool_proxy_url: spec.tool_proxy_url.as_ref(),
            },
            generation,
            |env| super::deployment_request_binding::apply_retained_journal_policy(spec, env),
            |request| super::home_mount_bridge::render(request, spec),
        )
    }
}

// formal: blocked — Preserve the existing exact provider observation and error mapping. | Adapter deployment validate_runtime_image and provider error conversion | Forward the same input to the checked original renderer. | hosted::deployment_bridge::tests::provider_fingerprint_has_a_stable_golden_encoding
pub fn validate_runtime_image(image: &str) -> crate::Result<()> {
    deployment::validate_runtime_image(image).map_err(Into::into)
}

// formal: blocked — Preserve the existing exact provider observation and error mapping. | Adapter deployment provider_request_fingerprint and provider error conversion | Forward the same input to the checked original renderer. | hosted::deployment_bridge::tests::provider_fingerprint_has_a_stable_golden_encoding
pub fn provider_request_fingerprint(request: &ProviderSandboxRequest) -> crate::Result<String> {
    deployment::provider_request_fingerprint(request).map_err(Into::into)
}

// formal: blocked — Preserve the existing exact provider observation and error mapping. | Adapter deployment provider_request_identity and provider error conversion | Forward the same input to the checked original renderer. | hosted::deployment_bridge::tests::rendered_runtime_identity_covers_nonzero_generation_image_and_contract
pub fn provider_request_identity(
    request: &ProviderSandboxRequest,
) -> crate::Result<ProviderIdentity> {
    deployment::provider_request_identity(request).map_err(Into::into)
}

// formal: blocked — Preserve the existing exact provider observation and error mapping. | Adapter deployment provider_metadata_identity and provider error conversion | Forward the same input to the checked original renderer. | hosted::deployment_bridge::tests::rendered_runtime_identity_covers_nonzero_generation_image_and_contract
pub fn provider_metadata_identity(
    metadata: &BTreeMap<String, String>,
) -> crate::Result<ProviderIdentity> {
    deployment::provider_metadata_identity(metadata).map_err(Into::into)
}

#[cfg(test)]
#[path = "deployment_tests.rs"]
mod tests;
