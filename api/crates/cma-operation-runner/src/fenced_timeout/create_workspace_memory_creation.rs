//! Workspace-derived operation identity and creation custody under the memory Store lock.

use crate::{
    memory_effect::{MemoryPreparation, plan_memory_creation},
    writer::{ClaimRequest, LeasePlan},
};
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_memory_creation_spec.rs");

// Rule — First memory creation uses the exact Workspace-derived operation ID and the eligible unclaimed preparation. An incumbent retains its own identity and selects the same live resume or expired custody transfer as the existing memory writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_creation_result(workspace, preparation, incumbent, request, result)))]
pub fn memory_workspace_creation(
    workspace: &str,
    preparation: MemoryPreparation,
    incumbent: Option<&ActiveOpLease>,
    request: ClaimRequest,
) -> LeasePlan {
    let mut operation_id = "workspace:".to_owned();
    operation_id.push_str(workspace);
    operation_id.push_str(":create");
    plan_memory_creation(preparation, incumbent, operation_id, request)
}
