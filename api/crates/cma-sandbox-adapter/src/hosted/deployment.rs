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
use super::deployment_route_policy::{environment_entry, model_route, EnvironmentEntry, ModelRoute};
use super::deployment_metadata_policy::{
    deployment_hash_length, deployment_hash_timeout, deployment_spec_admission, fingerprint_metadata_included, image_identity_matches,
    metadata_generation, metadata_text_valid, DeploymentSpecAdmission,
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
    // formal: open — Prove the complete rendered runtime admission, each environment field, optional overrides and ordered Home rendering. | hosted::deployment_route_policy::rendered_deployment_values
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
        let image_uri = spec
            .runtime_image
            .map(String::as_str)
            .unwrap_or(self.image.uri.as_str());
        if spec.runtime_image.is_some() {
            validate_runtime_image(image_uri)?;
        }
        if !super::deployment_policy::positive_generation(generation) {
            return Err(DeploymentError::Rejected(
                "runtime generation must be non-zero".into(),
            ).into());
        }

        let mut env = BTreeMap::from([
            ("HOME".to_string(), spec.home_directory.clone()),
            ("TERM".to_string(), "xterm-256color".to_string()),
            (
                "CHRONO_RUNTIME_CONTRACT".to_string(),
                RUNTIME_CONTRACT_VERSION.to_string(),
            ),
            (
                "CHRONO_RUNTIME_HOME".to_string(),
                spec.home_directory.clone(),
            ),
            ("CHRONO_SANDBOX_ID".to_string(), spec.sandbox_id.clone()),
            (
                "CHRONO_RUNTIME_GENERATION".to_string(),
                generation.to_string(),
            ),
            ("CHRONO_SANDBOX_REACHES".to_string(), spec.reaches.join(",")),
            (
                "CHRONO_UPSTREAM_BASE_URL".to_string(),
                if spec.own_credential {
                    String::new()
                } else {
                    scoped_model_base_url(
                        &self.upstream_base_url,
                        &self.platform_base_url,
                        &spec.reaches,
                    )
                },
            ),
            (
                "CHRONO_UPSTREAM_BIND".to_string(),
                MODEL_PROXY_BIND.to_string(),
            ),
            (
                "CHRONO_UPSTREAM_WIRE_API".to_string(),
                self.upstream_wire_api.to_owned(),
            ),
            (
                "CHRONO_PLATFORM_BASE_URL".to_string(),
                self.platform_base_url.to_owned(),
            ),
            (
                "CHRONO_PLATFORM_PROXY_BIND".to_string(),
                NYXID_PROXY_BIND.to_string(),
            ),
        ]);
        env.extend(service_credential_environment());
        if spec.has_home_volume {
            env.insert("TMPDIR".into(), super::hosted_home::TRANSFER_ROOT.into());
        }
        apply_journal(&mut env)?;
        if let Some(endpoint) = spec.tool_proxy_url {
            env.insert("CHRONO_TOOL_PROXY_URL".into(), endpoint.clone());
        }
        for (name, value) in spec.environment {
            match environment_entry(env.contains_key(name), name.as_bytes(), value.as_bytes()) {
                EnvironmentEntry::Reserved => return Err(DeploymentError::Rejected(format!(
                    "sandbox environment may not override reserved variable {name}"
                )).into()),
                EnvironmentEntry::Invalid => return Err(DeploymentError::Rejected(format!(
                    "sandbox environment variable {name:?} is invalid"
                )).into()),
                EnvironmentEntry::Allowed => { env.insert(name.clone(), value.clone()); }
            }
        }

        let mut metadata = BTreeMap::from([
            (SANDBOX_METADATA.to_string(), spec.sandbox_id.clone()),
            (
                RUNTIME_GENERATION_METADATA.to_string(),
                generation.to_string(),
            ),
            (RUNTIME_IMAGE_METADATA.to_string(), image_sha256(image_uri)),
            (
                RUNTIME_CONTRACT_METADATA.to_string(),
                RUNTIME_CONTRACT_VERSION.to_string(),
            ),
        ]);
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
            timeout: spec.timeout_seconds.or(self.default_timeout_seconds),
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

// formal: open — Check complete request framing with the recursive-key refusal, stable metadata selection, timeout and optional volumes before hashing. | hosted::deployment_metadata_policy::deployment_fingerprint_frame
pub fn provider_request_fingerprint(
    request: &ProviderSandboxRequest,
) -> DeploymentResult<String> {
    request.validate_volumes()?;
    let ProviderSandboxRequest {
        funded_until: _,
        image,
        entrypoint,
        env,
        resource_limits,
        timeout,
        metadata,
        volumes,
    } = request;
    if metadata.contains_key(SPEC_FINGERPRINT_METADATA) {
        return Err(DeploymentError::Rejected(
            "sandbox specification fingerprint is recursive".into(),
        ));
    }
    let mut digest = Sha256::new();
    digest.update(b"cma-provider-sandbox-request-v1\0");
    hash_string(&mut digest, &image.uri);
    hash_strings(&mut digest, entrypoint);
    hash_map(&mut digest, env);
    hash_map(&mut digest, resource_limits);
    let (tag, encoded_timeout) = deployment_hash_timeout(*timeout);
    digest.update([tag]);
    if let Some(timeout) = encoded_timeout {
        digest.update(timeout.to_be_bytes());
    }
    let stable_metadata = metadata.iter().filter(|(name, _)| fingerprint_metadata_included(name));
    hash_length(&mut digest, stable_metadata.clone().count());
    for (name, value) in stable_metadata {
        hash_string(&mut digest, name);
        hash_string(&mut digest, value);
    }
    // Existing volume-free runtime identities must survive this wire extension.
    // Bound volumes add a separate domain and cover every serialized mount field.
    if !volumes.is_empty() {
        digest.update(b"\0cma-provider-volumes-v1\0");
        let encoded = serde_json::to_string(volumes)
            .map_err(|error| DeploymentError::Rejected(format!("encode runtime volumes: {error}")))?;
        hash_string(&mut digest, &encoded);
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

// formal: open — Specify first missing/invalid label refusal and exact retained identity construction including generation. | hosted::deployment_metadata_policy::provider_metadata_admission
pub fn provider_metadata_identity(
    metadata: &BTreeMap<String, String>,
) -> DeploymentResult<ProviderIdentity> {
    let sandbox_id = required_metadata(metadata, SANDBOX_METADATA, "sandbox identity")?;
    if !metadata_text_valid(sandbox_id, 256)
    {
        return Err(DeploymentError::Rejected(
            "provider sandbox has an invalid sandbox identity".into(),
        ));
    }
    let spec_fingerprint = required_metadata(
        metadata,
        SPEC_FINGERPRINT_METADATA,
        "specification identity",
    )?;
    if !cma_runtime_wire::valid_home_identity(spec_fingerprint)
    {
        return Err(DeploymentError::Rejected(
            "provider sandbox has an invalid specification identity".into(),
        ));
    }
    let image = required_metadata(metadata, RUNTIME_IMAGE_METADATA, "image identity")?;
    if !cma_runtime_wire::valid_home_identity(image) {
        return Err(DeploymentError::Rejected(
            "provider sandbox has an invalid image identity".into(),
        ));
    }
    let runtime_contract =
        required_metadata(metadata, RUNTIME_CONTRACT_METADATA, "runtime contract")?;
    if !metadata_text_valid(runtime_contract, 64)
    {
        return Err(DeploymentError::Rejected(
            "provider sandbox has an invalid runtime contract".into(),
        ));
    }
    Ok(ProviderIdentity {
        sandbox_id: sandbox_id.clone(),
        generation: required_generation(metadata)?,
        image_sha256: image.clone(),
        spec_fingerprint: spec_fingerprint.clone(),
        runtime_contract: runtime_contract.clone(),
    })
}

// formal: core — Parse the actual nonblank generation label with the canonical decimal rule. | hosted::deployment_metadata_policy::metadata_generation
fn required_generation(metadata: &BTreeMap<String, String>) -> DeploymentResult<u64> {
    let value = required_metadata(metadata, RUNTIME_GENERATION_METADATA, "runtime generation")?;
    metadata_generation(value.as_bytes()).ok_or_else(|| {
        DeploymentError::Rejected("provider runtime generation is not canonical".into())
    })
}

// formal: blocked — Borrow the exact field by its original key, reject blank text with the Wire non-whitespace rule, and return the original value. | BTreeMap lookup and error formatting | Use actual key and retrieved text. | rendered_runtime_identity_covers_nonzero_generation_image_and_contract
fn required_metadata<'a>(
    metadata: &'a BTreeMap<String, String>,
    name: &str,
    description: &str,
) -> DeploymentResult<&'a String> {
    metadata
        .get(name)
        .filter(|value| cma_runtime_wire::has_non_whitespace(value))
        .ok_or_else(|| DeploymentError::Rejected(format!("provider sandbox has no {description}")))
}

// formal: blocked — Feed the size and every supplied string in the original slice order to the hash. | SHA-256 state and ordered slice iteration | Preserve each original length-prefixed byte sequence. | provider_fingerprint_has_a_stable_golden_encoding
fn hash_strings(digest: &mut Sha256, values: &[String]) {
    hash_length(digest, values.len());
    for value in values {
        hash_string(digest, value);
    }
}

// formal: blocked — Feed the size and every original key/value in BTreeMap order to the hash. | SHA-256 state and BTreeMap iteration | Preserve the actual ordered lengths and bytes. | provider_fingerprint_covers_every_stable_request_field
fn hash_map(digest: &mut Sha256, values: &BTreeMap<String, String>) {
    hash_length(digest, values.len());
    for (name, value) in values {
        hash_string(digest, name);
        hash_string(digest, value);
    }
}

// formal: blocked — Feed the original string size and bytes to the hash. | SHA-256 state | Preserve the original length and unmodified byte sequence. | provider_fingerprint_has_a_stable_golden_encoding
fn hash_string(digest: &mut Sha256, value: &str) {
    hash_length(digest, value.len());
    digest.update(value.as_bytes());
}

// formal: core — Encode the original saturated length in fixed big-endian order before the hash update. | hosted::deployment_metadata_policy::deployment_hash_length
fn hash_length(digest: &mut Sha256, length: usize) {
    digest.update(deployment_hash_length(length).to_be_bytes());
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
