//! Determine the memory writer's exact retained receiver and Home identity.

use super::create_workspace_memory_custody::MemoryWorkspaceCustodyError;
use super::create_workspace_runtime::WorkspaceParentPolicy;
use cma_sandbox_domain::{
    status::SandboxStatus,
    workspace_bootstrap::{workspace_bootstrap_allows, BootstrapUse},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_memory_target_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryRuntimeBinding<'a> {
    pub runtime: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryReceiver<'a, H> {
    pub runtime: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: H,
}

// Rule — In the memory writer only the exact authorized parent and child permit receiver selection. The runtime must retain the current nonzero generation and a nonempty boot, with a retained Home to inspect. All refusals before attachment identity are conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_receiver_result(policy, runtime, home, result)))]
pub fn memory_workspace_receiver<'a, H>(
    policy: WorkspaceParentPolicy<'a>,
    runtime: Option<MemoryRuntimeBinding<'a>>,
    home: Option<H>,
) -> Option<MemoryReceiver<'a, H>> {
    let parent = policy.parent;
    let child = policy.child;
    if parent.sandbox_id != child.sandbox_id
        || parent.owner != child.owner
        || !parent.credential_delivered
        || policy.capturing
        || policy.archive_pending
        || (!matches!(parent.status, SandboxStatus::Active)
            && !workspace_bootstrap_allows(parent, child, policy.runtime, BootstrapUse::Prepare))
    {
        return None;
    }
    let runtime = runtime?;
    let generation = runtime.generation?;
    if generation == 0 || generation != policy.runtime.high_water {
        return None;
    }
    let boot = runtime.boot?;
    if boot.is_empty() {
        return None;
    }
    let home = home?;
    Some(MemoryReceiver {
        runtime: runtime.runtime,
        generation,
        boot,
        home,
    })
}

// Rule — After selecting the exact retained receiver, a missing attachment conflicts, an identity validation/encoding error retains the original error, and success preserves every receiver coordinate and the exact attached Home identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_receiver_identity_result(receiver, result)))]
pub fn memory_workspace_receiver_identity<I, E>(
    receiver: MemoryReceiver<'_, Option<Result<I, E>>>,
) -> Result<MemoryReceiver<'_, I>, MemoryWorkspaceCustodyError<E>> {
    let identity = match receiver.home {
        None => return Err(MemoryWorkspaceCustodyError::Conflict),
        Some(Err(error)) => return Err(MemoryWorkspaceCustodyError::Observation(error)),
        Some(Ok(identity)) => identity,
    };
    Ok(MemoryReceiver {
        runtime: receiver.runtime,
        generation: receiver.generation,
        boot: receiver.boot,
        home: identity,
    })
}
