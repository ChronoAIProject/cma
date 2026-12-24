//! Native home transitions are returned one at a time for the worker to commit.
use std::time::Duration;

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::agent_sandbox::{NativePoolClaim, NativePoolClaimRequest, NativePoolControl};
use layer3_adapter::{AdapterError, RuntimeProvisionRequest, SandboxAdapter};

mod to_cma_pools;
pub(super) use to_cma_pools::next;
pub(super) use to_cma_pools::next_cleanup;
use to_cma_pools::rejected;

pub(super) async fn reserve(
    adapter: &dyn SandboxAdapter,
    request: &RuntimeProvisionRequest,
    mut home: SandboxHome,
) -> Result<SandboxHome, AdapterError> {
    let sandbox = layer2_core::SandboxId(request.spec.sandbox_id.clone());
    if home.request.sandbox_id != sandbox.as_str() {
        return Err(rejected("home reservation names a different Sandbox"));
    }
    let request =
        request
            .clone()
            .with_native_allocation_key(DeterministicKeyTree::runtime_allocation_name(
                sandbox.as_str(),
            ));
    home.request = adapter
        .reserve_home_request(&request, &home.request)
        .await?;
    home.validate(&sandbox)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    let pool = adapter.select_native_pool(&request, &home.request).await?;
    if let Some(image) = &request.native_canary_image {
        if pool
            .as_ref()
            .is_none_or(|binding| !binding.spec.cold_canary || &binding.spec.image != image)
        {
            return Err(rejected(
                "canary Sandbox native pool does not match its exact image",
            ));
        }
    }
    if let Some(pool) = pool {
        home.native_pool = Some(Box::new(SandboxNativePool {
            request: NativePoolClaimRequest {
                pool,
                home: home.request.clone(),
                runtime_generation: request.generation,
            },
            claim: None,
            cleanup: None,
            cleaned: false,
        }));
        home.validate(&sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    }
    Ok(home)
}

tokio::task_local! {
    // Scoped to the exact initial Create Home step by its fenced worker.
    pub(super) static INITIAL_CREATE_ASSIGNMENT: bool;
    // Scoped to one fenced cold Create: its Claim carries the Sandbox's
    // deterministic allocation key, which a journaled Create requires.
    pub(super) static COLD_CREATE_ALLOCATION: ();
}
