use serde::{Deserialize, Serialize};

mod state;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_spec.rs");

/// Provider lifecycle state observed without assuming a closed provider enum.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RuntimeLifecycle {
    pub state: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub reason: Option<String>,
}

impl RuntimeLifecycle {
    // Rule — Recognize the exact running lifecycle state with ASCII case folding, independent of its diagnostic reason.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_lifecycle_running_rule(self, result)))]
    pub fn is_running(&self) -> bool {
        let observed = self.state.as_str();
        state::is_running(observed.as_bytes())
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
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RuntimeLifecycle { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RuntimeLifecycle { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<Handle: serde::Serialize> serde::Serialize for RuntimeObservation<Handle> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, Handle: serde::Deserialize<'de>> serde::Deserialize<'de> for RuntimeObservation<Handle> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
