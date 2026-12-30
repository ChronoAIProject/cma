//! The retained Agent and runtime identities required to describe a resource.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_runtime_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeliverableRuntimeBinding<'a> {
    pub boot_id: Option<&'a str>,
    pub runtime_id: &'a str,
    pub runtime_version: &'a str,
    pub provision_generation: Option<u64>,
    pub bound_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeliverableRuntimeIdentity<'a> {
    pub sandbox_id: &'a str,
    pub sandbox_created_at: &'a str,
    pub workspace_id: &'a str,
    pub worktree_id: &'a str,
    pub agent_created_at: &'a str,
    pub creation_fingerprint: &'a str,
    pub conversation: Option<&'a str>,
    pub runtime: Option<DeliverableRuntimeBinding<'a>>,
}

/// Rule — Every retained ancestry, native conversation and runtime field must identify the exact authenticated request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_runtime_authority_result(requested, actual, result)))]
pub fn deliverable_runtime_authority(
    requested: DeliverableRuntimeIdentity<'_>,
    actual: DeliverableRuntimeIdentity<'_>,
) -> bool {
    let (
        Some(requested_conversation),
        Some(actual_conversation),
        Some(requested_runtime),
        Some(actual_runtime),
    ) = (
        requested.conversation,
        actual.conversation,
        requested.runtime,
        actual.runtime,
    )
    else {
        return false;
    };
    let boot_matches = match (requested_runtime.boot_id, actual_runtime.boot_id) {
        (Some(requested), Some(actual)) => requested == actual,
        (None, None) => true,
        _ => false,
    };
    let generation_matches = match (
        requested_runtime.provision_generation,
        actual_runtime.provision_generation,
    ) {
        (Some(requested), Some(actual)) => requested == actual,
        (None, None) => true,
        _ => false,
    };
    requested.sandbox_id == actual.sandbox_id
        && requested.sandbox_created_at == actual.sandbox_created_at
        && requested.workspace_id == actual.workspace_id
        && requested.worktree_id == actual.worktree_id
        && requested.agent_created_at == actual.agent_created_at
        && requested.creation_fingerprint == actual.creation_fingerprint
        && requested_conversation == actual_conversation
        && requested_runtime.runtime_id == actual_runtime.runtime_id
        && requested_runtime.runtime_version == actual_runtime.runtime_version
        && requested_runtime.bound_at == actual_runtime.bound_at
        && boot_matches
        && generation_matches
}
