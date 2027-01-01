//! Provider evidence for recovery when no runtime container can accept commands.
//! This is an observation only. The lifecycle owner must prove there are no Agents
//! and revalidate this exact observation immediately before suspension.
use serde::{Deserialize, Serialize};

use cma_runtime_wire::runtime::RuntimeHandle;

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NonexecutingRuntimeProof {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_bootstrap: Option<IdleBootstrapProof>,
    pub handle: RuntimeHandle,
    pub request_sha256: String,
    pub home_identity: String,
    pub sandbox_generation: i64,
    pub sandbox_resource_version: String,
    pub pod_name: String,
    pub pod_uid: String,
    pub pod_resource_version: String,
    pub runtime_container_id: String,
    pub runtime_restart_count: i32,
    pub state_sha256: String,
}

/// Full process/descriptor proof from the specifically supported legacy bootstrap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdleBootstrapProof {
    pub version: u32,
    pub pid_start_ticks: u64,
    pub binary_sha256: String,
    pub process_sha256: String,
}
