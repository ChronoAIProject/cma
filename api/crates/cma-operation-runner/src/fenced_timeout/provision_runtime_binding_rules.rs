//! Decide which post-provision observations can bind a cold runtime.

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_runtime_binding_rules_spec.rs");

/// A validated status authorizes binding. Absence and provider failure have distinct routes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProvisionRuntimeStatusAction<Status, ProviderError> {
    Bind(Status),
    Missing,
    ProviderFailure(ProviderError),
}

// Rule — Bind the original validated status, refuse its absence, or carry the original provider error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures provision_runtime_status_result(observed, action)))]
pub fn provision_runtime_status_action<Status, ProviderError>(
    observed: Result<Option<Status>, ProviderError>,
) -> ProvisionRuntimeStatusAction<Status, ProviderError> {
    match observed {
        Ok(Some(status)) => ProvisionRuntimeStatusAction::Bind(status),
        Ok(None) => ProvisionRuntimeStatusAction::Missing,
        Err(error) => ProvisionRuntimeStatusAction::ProviderFailure(error),
    }
}

// Rule — Bind the original returned handle and boot, pinned image, operation generation and sampled time, with the same generation as high water.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_runtime_binding_result(handle, boot_id, image, generation, bound_at, result)))]
pub fn provision_runtime_binding(
    handle: RuntimeHandle,
    boot_id: String,
    image: String,
    generation: u64,
    bound_at: String,
) -> (RuntimeBinding, u64) {
    (
        RuntimeBinding {
            boot_id: Some(boot_id),
            runtime_id: handle.0,
            runtime_version: image,
            provision_generation: Some(generation),
            bound_at,
        },
        generation,
    )
}

// Rule — Release only the exact parent after a successful save, or return the exact save failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_runtime_saved_result(parent, saved, result)))]
pub fn provision_runtime_saved<Parent, Error>(
    parent: Parent,
    saved: Result<(), Error>,
) -> Result<Parent, Error> {
    match saved {
        Ok(()) => Ok(parent),
        Err(error) => Err(error),
    }
}
