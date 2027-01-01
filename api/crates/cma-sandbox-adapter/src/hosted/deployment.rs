use std::collections::BTreeMap;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sha2::{Digest, Sha256};

pub use cma_sandbox_contract::agent_provider::SERVICE_CREDENTIAL_ENVIRONMENT_NAMES;
use cma_sandbox_contract::agent_provider::{SERVICE_CREDENTIAL_ENV_NAME, SERVICE_PROXY_ENV_NAME};
pub use crate::target_startup::image_sha256;
use crate::provider_model::{ProviderError, ProviderImage, ProviderSandboxRequest};
use cma_runtime_wire::runtime::RuntimeImage;
use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
use cma_sandbox_contract::runtime::SandboxCapacity;

pub use crate::codex_home::PLACEHOLDER_CREDENTIAL;
pub use crate::codex_config::MODEL_PROXY_BASE_URL;
pub const NYXID_PROXY_BASE_URL: &str = "http://127.0.0.2:9092";
const MODEL_PROXY_BIND: &str = "127.0.0.1:9091";
const NYXID_PROXY_BIND: &str = "127.0.0.2:9092";
pub use super::provider_identity::SANDBOX_METADATA;
pub const SPEC_FINGERPRINT_METADATA: &str = "cma/spec-sha256";
pub use super::provider_identity::CONTROL_PLANE_METADATA;
pub const RUNTIME_GENERATION_METADATA: &str = "cma/runtime-generation";
pub const RUNTIME_IMAGE_METADATA: &str = "cma/image-sha256";
pub const RUNTIME_CONTRACT_METADATA: &str = "cma/runtime-contract";

pub use super::provider_identity::ProviderIdentity;
use super::deployment_route_policy::{
    deployment_environment, deployment_image_plan, deployment_managed_upstream, deployment_timeout,
    deployment_metadata_fields, deployment_overrides, deployment_transfer_directory,
    model_route, DeploymentEnvironment, DeploymentImagePlan, DeploymentOverrideRefusal, ModelRoute,
};
use super::deployment_metadata_policy::{
    deployment_spec_admission, image_identity_matches,
    provider_metadata_admission, MetadataField, ProviderMetadataRefusal, DeploymentSpecAdmission,
};

/// Borrow the public deployment configuration without moving caller ownership.
pub struct DeploymentRef<'a> {
    pub image: &'a RuntimeImage,
    pub upstream_base_url: &'a str,
    pub upstream_wire_api: &'a str,
    pub platform_base_url: &'a str,
    pub default_timeout_seconds: Option<u64>,
}

/// Borrow every field used in provider rendering from the original Sandbox specification.
pub struct DeploymentSpecRef<'a> {
    pub sandbox_id: &'a String,
    pub capacity: &'a SandboxCapacity,
    pub runtime_image: Option<&'a String>,
    pub environment: &'a BTreeMap<String, String>,
    pub reaches: &'a [String],
    pub own_credential: bool,
    pub home_directory: &'a String,
    pub supervisor_program: &'a String,
    pub timeout_seconds: Option<u64>,
    pub created_by: Option<&'a String>,
    pub has_home_volume: bool,
    pub tool_proxy_url: Option<&'a String>,
}

#[derive(Debug)]
pub enum DeploymentError {
    Rejected(String),
    Provider(ProviderError),
    Wire(cma_runtime_wire::runtime_failure::WireValueError),
}

impl From<ProviderError> for DeploymentError {
    // formal: no decision — Preserve the exact provider error for the caller.
    fn from(error: ProviderError) -> Self {
        Self::Provider(error)
    }
}

impl From<cma_runtime_wire::runtime_failure::WireValueError> for DeploymentError {
    // formal: no decision — Preserve the original Wire refusal.
    fn from(error: cma_runtime_wire::runtime_failure::WireValueError) -> Self {
        Self::Wire(error)
    }
}

type DeploymentResult<T> = Result<T, DeploymentError>;

// formal: no decision — Supply the original fixed credential environment fields.
fn service_credential_environment() -> [(String, String); 2] {
    [
        (SERVICE_PROXY_ENV_NAME.into(), NYXID_PROXY_BASE_URL.into()),
        (SERVICE_CREDENTIAL_ENV_NAME.into(), PLACEHOLDER_CREDENTIAL.into()),
    ]
}

impl DeploymentRef<'_> {
    /// Render one exact non-zero provider runtime generation.
    // formal: core — Render the selected runtime image and reserved environment with the checked deployment projections, and apply the original journal, override and Home effects in order. | hosted::deployment_route_policy::deployment_environment
    pub fn render_runtime<E>(
        &self,
        spec: &DeploymentSpecRef<'_>,
        generation: u64,
        apply_journal: impl FnOnce(&mut BTreeMap<String, String>) -> Result<(), E>,
        render_home: impl FnOnce(&mut ProviderSandboxRequest) -> Result<(), E>,
    ) -> Result<ProviderSandboxRequest, E>
    where
        E: From<DeploymentError>,
    {
        validate_spec(spec)?;
        let image = spec.runtime_image.map(String::as_str);
        let default = self.image.uri.as_str();
        let plan = match deployment_image_plan(image, default, false, generation) {
            DeploymentImagePlan::Validate(image_uri) => {
                validate_runtime_image(image_uri)?;
                deployment_image_plan(image, default, true, generation)
            }
            plan => plan,
        };
        let image_uri = match plan {
            DeploymentImagePlan::Use(image) => image,
            DeploymentImagePlan::RejectGeneration => return Err(DeploymentError::Rejected(
                "runtime generation must be non-zero".into(),
            ).into()),
            DeploymentImagePlan::Validate(_) => unreachable!("the configured image was validated"),
        };

        let generation = generation.to_string();
        let reaches = spec.reaches.join(",");
        let upstream = if deployment_managed_upstream(spec.own_credential) {
            scoped_model_base_url(self.upstream_base_url, self.platform_base_url, spec.reaches)
        } else {
            String::new()
        };
        let mut env = BTreeMap::from(deployment_environment(DeploymentEnvironment {
            home: spec.home_directory,
            contract: RUNTIME_CONTRACT_VERSION,
            sandbox: spec.sandbox_id,
            generation: &generation,
            reaches: &reaches,
            upstream: &upstream,
            upstream_bind: MODEL_PROXY_BIND,
            wire_api: self.upstream_wire_api,
            platform: self.platform_base_url,
            platform_bind: NYXID_PROXY_BIND,
        }).map(|(key, value)| (key.to_owned(), value.to_owned())));
        env.extend(service_credential_environment());
        if let Some(directory) = deployment_transfer_directory(spec.has_home_volume, super::hosted_home::TRANSFER_ROOT) {
            env.insert("TMPDIR".into(), directory.into());
        }
        apply_journal(&mut env)?;
        if let Some(endpoint) = spec.tool_proxy_url {
            env.insert("CHRONO_TOOL_PROXY_URL".into(), endpoint.clone());
        }
        let overrides: Vec<_> = spec.environment.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        // The original input is a BTreeMap, so its keys are unique. Checking
        // them in iteration order against the original environment preserves
        // the first refusal that would be observed during insertion.
        match deployment_overrides(&overrides, |name| env.contains_key(name)) {
            Err(DeploymentOverrideRefusal::Reserved(index)) => {
                let name = overrides[index].0;
                return Err(DeploymentError::Rejected(format!("sandbox environment may not override reserved variable {name}")).into());
            }
            Err(DeploymentOverrideRefusal::Invalid(index)) => {
                let name = overrides[index].0;
                return Err(DeploymentError::Rejected(format!("sandbox environment variable {name:?} is invalid")).into());
            }
            Ok(()) => {},
        }
        for (name, value) in overrides {
            env.insert(name.to_owned(), value.to_owned());
        }

        let image_identity = image_sha256(image_uri);
        let mut metadata = BTreeMap::from(deployment_metadata_fields(
            spec.sandbox_id, &generation, &image_identity, RUNTIME_CONTRACT_VERSION,
        ).map(|(key, value)| (key.to_owned(), value.to_owned())));
        if let Some(created_by) = spec.created_by {
            metadata.insert(CONTROL_PLANE_METADATA.to_string(), created_by.clone());
        }

        let mut request = ProviderSandboxRequest {
            funded_until: None,
            image: ProviderImage {
                uri: image_uri.to_owned(),
            },
            entrypoint: vec![spec.supervisor_program.clone()],
            env,
            resource_limits: BTreeMap::from([
                ("cpu".to_string(), format!("{}m", spec.capacity.cpu_millis)),
                (
                    "memory".to_string(),
                    format!("{}Mi", spec.capacity.memory_mib),
                ),
            ]),
            timeout: deployment_timeout(spec.timeout_seconds, self.default_timeout_seconds),
            metadata,
            volumes: Vec::new(),
        };
        render_home(&mut request)?;
        request.metadata.insert(
            SPEC_FINGERPRINT_METADATA.to_string(),
            provider_request_fingerprint(&request)?,
        );
        Ok(request)
    }
}

// formal: core — Choose the original managed-origin model route from the parsed URL origin/path and the actual reaches list. | hosted::deployment_route_policy::model_route
pub fn scoped_model_base_url(
    configured: &str,
    platform: &str,
    reaches: &[String],
) -> String {
    let (Ok(mut upstream), Ok(platform)) = (
        reqwest::Url::parse(configured),
        reqwest::Url::parse(platform),
    ) else {
        return configured.to_owned();
    };
    let service = match model_route(upstream.origin() == platform.origin(), upstream.path(), reaches) {
        ModelRoute::Public => "chrono-llm-public",
        ModelRoute::Private => "chrono-llm",
        ModelRoute::Keep => return configured.to_owned(),
    };
    upstream.set_path(&format!("/api/v1/proxy/s/{service}"));
    upstream.to_string()
}

// formal: core — Classify the original last digest separator and immutable reference bytes. | hosted::deployment_policy::image_reference
pub fn validate_runtime_image(image: &str) -> DeploymentResult<()> {
    let parts = image.rsplit_once("@sha256:").map(|(name, digest)| (name.as_bytes(), digest.as_bytes()));
    match super::deployment_policy::image_reference(parts) {
        super::deployment_policy::ImageReference::MissingDigest => Err(DeploymentError::Rejected(
            "runtime image must be pinned by digest".into(),
        )),
        super::deployment_policy::ImageReference::Invalid => Err(DeploymentError::Rejected(
            "runtime image must be a valid immutable OCI reference".into(),
        )),
        super::deployment_policy::ImageReference::Valid => Ok(()),
    }
}

// formal: core — Validate volumes, refuse a recursive metadata key, and stream the complete ordered provider request frame before hashing. | hosted::provider_fingerprint_framing::encode_provider_fingerprint_base
pub fn provider_request_fingerprint(
    request: &ProviderSandboxRequest,
) -> DeploymentResult<String> {
    use super::provider_fingerprint_framing::{encode_provider_fingerprint_base, encode_provider_fingerprint_volumes};
    request.validate_volumes()?;
    let ProviderSandboxRequest {
        funded_until: _, image, entrypoint, env, resource_limits, timeout, metadata, volumes,
    } = request;
    if metadata.contains_key(SPEC_FINGERPRINT_METADATA) {
        return Err(DeploymentError::Rejected(
            "sandbox specification fingerprint is recursive".into(),
        ));
    }
    let env: Vec<_> = env.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let resource_limits: Vec<_> = resource_limits.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let metadata: Vec<_> = metadata.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let mut digest = Sha256::new();
    encode_provider_fingerprint_base(&mut digest, &image.uri, entrypoint, &env, &resource_limits, *timeout, &metadata)
        .map_err(|()| DeploymentError::Rejected("sandbox specification fingerprint is recursive".into()))?;
    // Existing volume-free runtime identities must survive this wire extension.
    // Bound volumes add a separate domain and cover every serialized mount field.
    if !volumes.is_empty() {
        let encoded = serde_json::to_string(volumes)
            .map_err(|error| DeploymentError::Rejected(format!("encode runtime volumes: {error}")))?;
        encode_provider_fingerprint_volumes(&mut digest, Some(&encoded));
    }
    Ok(URL_SAFE_NO_PAD.encode(digest.finalize()))
}

// formal: core — Compare the actual metadata identity with the SHA-256 digest derived from the original image URI. | hosted::deployment_metadata_policy::image_identity_matches
pub fn provider_request_identity(
    request: &ProviderSandboxRequest,
) -> DeploymentResult<ProviderIdentity> {
    let identity = provider_metadata_identity(&request.metadata)?;
    if !image_identity_matches(&identity.image_sha256, &image_sha256(&request.image.uri)) {
        return Err(DeploymentError::Rejected(
            "provider request has an invalid image identity".into(),
        ));
    }
    Ok(identity)
}

// formal: core — Read the actual provider labels in their original order, returning the first refusal or the exact retained identity. | hosted::deployment_metadata_policy::provider_metadata_admission
pub fn provider_metadata_identity(
    metadata: &BTreeMap<String, String>,
) -> DeploymentResult<ProviderIdentity> {
    let view = provider_metadata_admission(|field| {
        let key = match field {
            MetadataField::Sandbox => SANDBOX_METADATA,
            MetadataField::Specification => SPEC_FINGERPRINT_METADATA,
            MetadataField::Image => RUNTIME_IMAGE_METADATA,
            MetadataField::Contract => RUNTIME_CONTRACT_METADATA,
            MetadataField::Generation => RUNTIME_GENERATION_METADATA,
        };
        metadata.get(key).map(String::as_str)
    }).map_err(|error| {
        use MetadataField::*;
        match error {
            ProviderMetadataRefusal::Missing(field) => {
                let description = match field {
                    Sandbox => "sandbox identity",
                    Specification => "specification identity",
                    Image => "image identity",
                    Contract => "runtime contract",
                    Generation => "runtime generation",
                };
                DeploymentError::Rejected(format!("provider sandbox has no {description}"))
            }
            ProviderMetadataRefusal::Invalid(field) => {
                let message = match field {
                    Sandbox => "provider sandbox has an invalid sandbox identity",
                    Specification => "provider sandbox has an invalid specification identity",
                    Image => "provider sandbox has an invalid image identity",
                    Contract => "provider sandbox has an invalid runtime contract",
                    Generation => "provider runtime generation is not canonical",
                };
                DeploymentError::Rejected(message.into())
            }
        }
    })?;
    Ok(ProviderIdentity {
        sandbox_id: view.sandbox.to_owned(),
        generation: view.generation,
        image_sha256: view.image.to_owned(),
        spec_fingerprint: view.specification.to_owned(),
        runtime_contract: view.contract.to_owned(),
    })
}

// formal: core — Preserve first refusal for the actual sandbox, both capacity fields and both paths. | hosted::deployment_metadata_policy::deployment_spec_admission
fn validate_spec(spec: &DeploymentSpecRef<'_>) -> DeploymentResult<()> {
    match deployment_spec_admission(
        spec.sandbox_id, spec.capacity.cpu_millis, spec.capacity.memory_mib,
        spec.home_directory.as_bytes(), spec.supervisor_program.as_bytes(),
    ) {
        DeploymentSpecAdmission::InvalidSandbox => Err(DeploymentError::Rejected("sandbox id is invalid".into())),
        DeploymentSpecAdmission::InvalidCapacity => Err(DeploymentError::Rejected("sandbox capacity must be greater than zero".into())),
        DeploymentSpecAdmission::InvalidPaths => Err(DeploymentError::Rejected("sandbox home and supervisor program must be absolute paths".into())),
        DeploymentSpecAdmission::Accepted => Ok(()),
    }
}
