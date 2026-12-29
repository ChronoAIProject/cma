use std::collections::BTreeMap;

use cma_runtime_wire::runtime::{RuntimeImage, DEFAULT_HOME_DIRECTORY, DEFAULT_SUPERVISOR_PROGRAM};
use serde::{Deserialize, Serialize};

use super::SandboxCapacity;

/// Everything needed to provision one sandbox, excluding credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Home: Deserialize<'de>"))]
pub struct SandboxSpec<Home> {
    pub sandbox_id: String,
    pub capacity: SandboxCapacity,
    /// An optional immutable image selected by Image Manager for this
    /// Sandbox.  `None` means the deployment-owned system default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_image: Option<String>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    /// Effective journal recovery on this retained runtime generation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_journal_recovery: Option<bool>,
    #[serde(default)]
    pub reaches: Vec<String>,
    pub own_credential: bool,
    pub home_directory: String,
    pub supervisor_program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_volume: Option<Box<Home>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_proxy_url: Option<String>,
}

impl<Home> Default for SandboxSpec<Home> {
    // formal: no decision — Build the original literal specification defaults.
    fn default() -> Self {
        Self {
            sandbox_id: String::new(),
            capacity: SandboxCapacity::default(),
            runtime_image: None,
            environment: BTreeMap::new(),
            retained_journal_recovery: None,
            reaches: Vec::new(),
            own_credential: false,
            home_directory: DEFAULT_HOME_DIRECTORY.to_string(),
            supervisor_program: DEFAULT_SUPERVISOR_PROGRAM.to_string(),
            timeout_seconds: None,
            created_by: None,
            home_volume: None,
            tool_proxy_url: None,
        }
    }
}

/// Generation-specific provider provisioning request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeProvisionRequest<Home, Release> {
    /// Funding authority is persisted separately and injected for each effect;
    /// mutable coverage must not change an immutable provisioning receipt digest.
    #[serde(skip)]
    pub funded_until: Option<u64>,
    /// Verified, request-scoped descriptor for a canary's native home.
    #[serde(skip)]
    pub native_canary_image: Option<RuntimeImage>,
    /// Logical name captured with the admitted direct native allocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_allocation_key: Option<String>,
    pub generation: u64,
    pub spec: SandboxSpec<Home>,
    /// The release this operation was admitted against. It supplies the image
    /// only when the spec records none, so it never enters the receipt digest.
    #[serde(skip)]
    pub released: Option<Release>,
}

impl<Home, Release> RuntimeProvisionRequest<Home, Release> {
    // formal: no decision — Store the supplied generation and specification with empty optional authority.
    pub fn new(generation: u64, spec: SandboxSpec<Home>) -> Self {
        Self {
            generation,
            spec,
            funded_until: None,
            native_canary_image: None,
            native_allocation_key: None,
            released: None,
        }
    }

    /// Render new work from the release captured at its admission.
    // formal: no decision — Store the supplied release and preserve all other fields.
    pub fn with_released(mut self, released: Release) -> Self {
        self.released = Some(released);
        self
    }

    // formal: no decision — Store the supplied allocation key and preserve all other fields.
    pub fn with_native_allocation_key(mut self, key: String) -> Self {
        self.native_allocation_key = Some(key);
        self
    }
}

/// Exact provider runtime that a replacement control plane intends to adopt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeAdoptionRequest<Handle, Home> {
    pub generation: u64,
    pub handle: Handle,
    pub spec: SandboxSpec<Home>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_image: Option<String>,
}

impl<Handle, Home> RuntimeAdoptionRequest<Handle, Home> {
    // formal: no decision — Store the supplied generation, address and specification with no expected image.
    pub fn new(generation: u64, handle: Handle, spec: SandboxSpec<Home>) -> Self {
        Self {
            generation,
            handle,
            spec,
            expected_image: None,
        }
    }

    /// Adopt the persisted image before rotating it to the current deployment.
    #[must_use]
    // formal: no decision — Store the converted image value and preserve all other fields.
    pub fn with_expected_image(mut self, image: impl Into<String>) -> Self {
        self.expected_image = Some(image.into());
        self
    }
}
