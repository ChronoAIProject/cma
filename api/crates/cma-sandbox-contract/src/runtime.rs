use serde::{Deserialize, Serialize};

mod state;
#[cfg(verus_keep_ghost)]
include!("runtime_spec.rs");

/// Provider lifecycle state observed without assuming a closed provider enum.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeLifecycle {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl RuntimeLifecycle {
    // formal: core — Recognize only running with ASCII case folding. | runtime::state::is_running
    pub fn is_running(&self) -> bool {
        state::is_running(self.state.as_bytes())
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
    // formal: no decision — Carry the fixed default CPU and memory reservations into the value.
    fn default() -> Self {
        Self {
            cpu_millis: 1_000,
            memory_mib: 1_024,
        }
    }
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
pub struct RuntimeTransitionPermit<Handle> {
    pub runtime: Handle,
    pub generation: u64,
    pub controller_uid: String,
    pub resource_version: String,
    pub operation_id: String,
    pub action: RuntimeTransitionAction,
}

/// Complete non-secret identity observed for one provider runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeObservation<Handle> {
    pub sandbox_id: String,
    pub generation: u64,
    pub handle: Handle,
    /// URL-safe base64 encoding of the SHA-256 image-reference digest.
    pub image_sha256: String,
    pub spec_fingerprint: String,
    pub runtime_contract: String,
    pub lifecycle: RuntimeLifecycle,
}

/// Exact provider evidence from a terminated runtime incarnation, when available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeTermination {
    pub out_of_memory: bool,
    pub finished_at: String,
}

/// Provider and process observations collected within one adoption operation.
/// This contains observations, never reusable dispatch authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeInspection<Handle, Status> {
    pub observation: RuntimeObservation<Handle>,
    pub status: Option<Status>,
}
