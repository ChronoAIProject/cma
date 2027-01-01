use std::collections::BTreeMap;

use crate::provider::ProviderSandboxRequest;
#[cfg(test)]
use crate::provider::ProviderImage;
use cma_sandbox_adapter::hosted_deployment::{self as deployment, DeploymentError, DeploymentRef, DeploymentSpecRef};
use crate::{
    AdapterCapabilities, AdapterError, RuntimeContract, RuntimeImage, SandboxSpec,
    RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};

pub use deployment::{
    MODEL_PROXY_BASE_URL, NYXID_PROXY_BASE_URL, PLACEHOLDER_CREDENTIAL,
    SERVICE_CREDENTIAL_ENVIRONMENT_NAMES,
};
pub(crate) use deployment::{image_sha256, scoped_model_base_url, ProviderIdentity};
#[cfg(test)]
pub(super) use deployment::SANDBOX_METADATA;
pub(super) use deployment::CONTROL_PLANE_METADATA;
#[cfg(test)]
pub(super) use deployment::{
    SPEC_FINGERPRINT_METADATA, RUNTIME_GENERATION_METADATA, RUNTIME_IMAGE_METADATA,
    RUNTIME_CONTRACT_METADATA,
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
    pub(crate) fn render_adoption(
        &self,
        adoption: &crate::RuntimeAdoptionRequest,
        generation: u64,
    ) -> crate::Result<ProviderSandboxRequest> {
        let mut retained = self.clone();
        if let Some(image) = &adoption.expected_image {
            retained.image.uri.clone_from(image);
        }
        let request = retained.render_runtime(&adoption.spec, generation)?;
        if adoption
            .expected_image
            .as_ref()
            .is_some_and(|image| image != &request.image.uri)
        {
            return Err(AdapterError::Rejected(
                "persisted runtime image conflicts with its specification".into(),
            ));
        }
        Ok(request)
    }

    pub fn contract(&self) -> crate::Result<RuntimeContract> {
        RuntimeContract::admit(&self.image.uri, &self.image.labels)
    }

    pub fn capabilities(&self) -> AdapterCapabilities {
        self.contract()
            .map(RuntimeContract::capabilities)
            .unwrap_or_default()
    }

    /// Render one provider request without placing any real credential in it.
    pub fn render(&self, spec: &SandboxSpec) -> crate::Result<ProviderSandboxRequest> {
        self.render_runtime(spec, 1)
    }

    /// Render one exact non-zero provider runtime generation.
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
        }.render_runtime(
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
            |env| super::deployment_request::apply_retained_journal_policy(spec, env),
            |request| super::home::render(request, spec),
        )
    }
}

impl From<DeploymentError> for AdapterError {
    fn from(error: DeploymentError) -> Self {
        match error {
            DeploymentError::Rejected(detail) => Self::Rejected(detail),
            DeploymentError::Provider(error) => error.into(),
            DeploymentError::Wire(error) => error.into(),
        }
    }
}

pub(crate) fn validate_runtime_image(image: &str) -> crate::Result<()> {
    deployment::validate_runtime_image(image).map_err(Into::into)
}

pub(crate) fn provider_request_fingerprint(request: &ProviderSandboxRequest) -> crate::Result<String> {
    deployment::provider_request_fingerprint(request).map_err(Into::into)
}

pub(crate) fn provider_request_identity(request: &ProviderSandboxRequest) -> crate::Result<ProviderIdentity> {
    deployment::provider_request_identity(request).map_err(Into::into)
}

pub(super) fn provider_metadata_identity(metadata: &BTreeMap<String, String>) -> crate::Result<ProviderIdentity> {
    deployment::provider_metadata_identity(metadata).map_err(Into::into)
}

#[cfg(test)]
#[path = "deployment_tests.rs"]
mod tests;
