use std::borrow::Borrow;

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

impl Borrow<String> for RuntimeHandle {
    // formal: no decision — Borrow the exact opaque runtime address.
    fn borrow(&self) -> &String {
        &self.0
    }
}

pub use cma_sandbox_contract::runtime::{
    RuntimeLifecycle, RuntimeTermination, RuntimeTransitionAction, SandboxCapacity,
};

pub type RuntimeObservation = cma_sandbox_contract::runtime::RuntimeObservation<RuntimeHandle>;
pub type RuntimeTransitionPermit =
    cma_sandbox_contract::runtime::RuntimeTransitionPermit<RuntimeHandle>;

pub type SandboxSpec = cma_sandbox_contract::runtime::SandboxSpec<crate::HomeVolumeAttachment>;
pub type RuntimeProvisionRequest = cma_sandbox_contract::runtime::RuntimeProvisionRequest<
    crate::HomeVolumeAttachment,
    crate::ReleasedRuntime,
>;
pub type RuntimeAdoptionRequest = cma_sandbox_contract::runtime::RuntimeAdoptionRequest<
    RuntimeHandle,
    crate::HomeVolumeAttachment,
>;

/// Re-read the durable authority for the exact retained runtime before publication.
#[async_trait::async_trait]
pub trait RetainedRuntimeAuthority: Send + Sync {
    async fn revalidate(&self) -> crate::Result<()>;
}

/// Provider and process observations collected within one adoption operation.
/// This contains observations, never reusable dispatch authority.
pub type RuntimeInspection =
    cma_sandbox_contract::runtime::RuntimeInspection<RuntimeHandle, crate::RuntimeStatus>;

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
