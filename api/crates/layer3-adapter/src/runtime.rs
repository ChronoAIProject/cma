use std::collections::BTreeMap;

pub use cma_runtime_wire::runtime::{
    CommandReceipt, GithubCredentialRoute, PlatformServiceRoute, RuntimeCredential, RuntimeImage,
    DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES, DEFAULT_COMMAND_TIMEOUT_SECONDS, DEFAULT_HOME_DIRECTORY,
    DEFAULT_SUPERVISOR_PROGRAM, DEFAULT_TOTAL_TIMEOUT_SECONDS,
};

use serde::{Deserialize, Serialize};

/// Provider-owned opaque runtime address.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuntimeHandle(pub String);

impl RuntimeHandle {
    /// Physical native member aliases for conservative startup scheduling only.
    /// This parsing grants no ownership; adoption must still prove the current object.
    pub fn native_member_identity(&self) -> crate::Result<Option<(&str, &str)>> {
        if self.0.starts_with("agent-sandbox:") {
            crate::agent_sandbox::parse_handle(self).map(Some)
        } else {
            Ok(None)
        }
    }
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Provider lifecycle state observed without assuming a closed provider enum.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeLifecycle {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl RuntimeLifecycle {
    pub fn is_running(&self) -> bool {
        self.state.eq_ignore_ascii_case("running")
    }
}

/// Numeric provider reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCapacity {
    pub cpu_millis: u32,
    pub memory_mib: u32,
}

impl Default for SandboxCapacity {
    fn default() -> Self {
        Self {
            cpu_millis: 1_000,
            memory_mib: 1_024,
        }
    }
}

/// Everything needed to provision one sandbox, excluding credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxSpec {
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
    pub home_volume: Option<Box<crate::HomeVolumeAttachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_proxy_url: Option<String>,
}

impl Default for SandboxSpec {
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
pub struct RuntimeProvisionRequest {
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
    pub spec: SandboxSpec,
    /// The release this operation was admitted against. It supplies the image
    /// only when the spec records none, so it never enters the receipt digest.
    #[serde(skip)]
    pub released: Option<crate::ReleasedRuntime>,
}

impl RuntimeProvisionRequest {
    pub fn new(generation: u64, spec: SandboxSpec) -> Self {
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
    pub fn with_released(mut self, released: crate::ReleasedRuntime) -> Self {
        self.released = Some(released);
        self
    }

    pub fn with_native_allocation_key(mut self, key: String) -> Self {
        self.native_allocation_key = Some(key);
        self
    }
}

/// Exact provider runtime that a replacement control plane intends to adopt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeAdoptionRequest {
    pub generation: u64,
    pub handle: RuntimeHandle,
    pub spec: SandboxSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_image: Option<String>,
}

impl RuntimeAdoptionRequest {
    pub fn new(generation: u64, handle: RuntimeHandle, spec: SandboxSpec) -> Self {
        Self {
            generation,
            handle,
            spec,
            expected_image: None,
        }
    }

    /// Adopt the persisted image before rotating it to the current deployment.
    #[must_use]
    pub fn with_expected_image(mut self, image: impl Into<String>) -> Self {
        self.expected_image = Some(image.into());
        self
    }
}

/// Re-read the durable authority for the exact retained runtime before publication.
#[async_trait::async_trait]
pub trait RetainedRuntimeAuthority: Send + Sync {
    async fn revalidate(&self) -> crate::Result<()>;
}

/// Physical transition authorized by a recorded lifecycle operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeTransitionAction {
    Suspend,
    Resume,
}

/// Original provider write preconditions. Persist this permit before dispatch
/// and reuse its resource version on every attempt for this operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeTransitionPermit {
    pub runtime: RuntimeHandle,
    pub generation: u64,
    pub controller_uid: String,
    pub resource_version: String,
    pub operation_id: String,
    pub action: RuntimeTransitionAction,
}

/// Complete non-secret identity observed for one provider runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeObservation {
    pub sandbox_id: String,
    pub generation: u64,
    pub handle: RuntimeHandle,
    /// URL-safe base64 encoding of the SHA-256 image-reference digest.
    pub image_sha256: String,
    pub spec_fingerprint: String,
    pub runtime_contract: String,
    pub lifecycle: RuntimeLifecycle,
}

/// Provider and process observations collected within one adoption operation.
/// This contains observations, never reusable dispatch authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeInspection {
    pub observation: RuntimeObservation,
    pub status: Option<crate::RuntimeStatus>,
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

/// Exact provider evidence from a terminated runtime incarnation, when available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeTermination {
    pub out_of_memory: bool,
    pub finished_at: String,
}
