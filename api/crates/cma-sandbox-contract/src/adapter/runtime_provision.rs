//! Default provisioning preserves the legacy first-generation contract.
use super::{AdapterError, Result, RuntimeHandle, RuntimeProvisionRequest, SandboxAdapter, SandboxAdapterTypes};

use super::default_rules::{provision_route, ProvisionRoute};

// formal: core — Route the original default creation using its actual funding and generation. | Provider provisioning | Call the original provision operation only on the admitted initial generation. | adapter::default_rules::provision_route
pub(super) async fn provision<F: SandboxAdapterTypes, A: SandboxAdapter<F> + ?Sized>(
    adapter: &A,
    request: &RuntimeProvisionRequest<F>,
) -> Result<RuntimeHandle> {
    match provision_route(request.funded_until.is_some(), request.generation) {
        ProvisionRoute::Funded => Err(super::unsupported(
            "funded provider creation is unavailable",
        )),
        ProvisionRoute::MissingGeneration => Err(AdapterError::Rejected(
            "runtime generation must be non-zero".into(),
        )),
        ProvisionRoute::InitialGeneration => adapter.provision(&request.spec).await,
        ProvisionRoute::LaterGeneration => Err(super::unsupported(
            "generation-specific provisioning is not supported",
        )),
    }
}
