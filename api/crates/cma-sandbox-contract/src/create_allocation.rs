use cma_runtime_wire::{home_volume::HomeVolumeScope, runtime::RuntimeHandle};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_allocation_spec.rs");

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAllocation {
    pub sandbox_id: String,
    pub allocation_id: String,
    pub operation_id: String,
    pub originating_fence: u64,
    pub runtime_generation: u64,
}

// Rule — Match the retained Sandbox ID and generation before copying the admitted Create allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == create_dispatch_identity_rule(
        admitted_sandbox_id, admitted_generation, sandbox_id, runtime_generation,
    ),
))]
pub fn create_dispatch_matches(
    admitted_sandbox_id: &str,
    admitted_generation: u64,
    sandbox_id: &str,
    runtime_generation: u64,
) -> bool {
    admitted_sandbox_id == sandbox_id && admitted_generation == runtime_generation
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocationResource {
    Sandbox,
    Claim,
}

/// The immutable record of one provider POST, persisted before the request is sent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationPost {
    pub allocation: CreateAllocation,
    pub scope: HomeVolumeScope,
    pub namespace: String,
    pub resource: AllocationResource,
    pub name: String,
    pub request_digest: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationObject {
    pub uid: String,
    pub resource_version: String,
}

/// Current rollback custody. The original allocation identity survives takeover.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateAllocationRollback<Claim> {
    pub allocation: CreateAllocation,
    pub owner_member: String,
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub action_key: String,
    pub original_runtime: Option<RuntimeHandle>,
    pub native_claim: Option<Box<Claim>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateAllocationClaim<Request, Claim> {
    pub request: Request,
    pub recorded: Option<Claim>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedAllocationPost<Cleanup> {
    pub post: AllocationPost,
    pub object: Option<AllocationObject>,
    pub claim_cleanup: Option<Cleanup>,
    pub refused: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AllocationSend {
    /// This invocation alone acquired permission to issue the POST.
    Send,
    /// A prior invocation may have sent the request. Only observation is allowed.
    Observe(Option<AllocationObject>),
    Refused,
    Closed,
}
