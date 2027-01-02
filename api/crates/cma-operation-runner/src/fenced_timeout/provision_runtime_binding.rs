//! Read back the provisioned cold runtime and save its first binding.

use std::future::Future;

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

use super::provision_runtime_binding_rules::{
    provision_runtime_binding, provision_runtime_saved, provision_runtime_status_action,
    ProvisionRuntimeStatusAction,
};

/// Effects for binding one already returned runtime handle to the executing parent.
pub trait ProvisionRuntimeBindingPort: Sync {
    type Request: Sync;
    type Parent: Send;
    type ProviderError: Send;
    type Error: Send;

    fn status(
        &self,
        request: &Self::Request,
        handle: &RuntimeHandle,
    ) -> impl Future<Output = Result<Option<RuntimeStatus>, Self::ProviderError>> + Send;
    fn provider_failure(&self, error: Self::ProviderError) -> Self::Error;
    fn missing_status(&self) -> Self::Error;
    fn bound_at(&self) -> String;
    fn apply(&self, parent: &mut Self::Parent, binding: RuntimeBinding, high_water: u64);
    fn save(
        &self,
        parent: &mut Self::Parent,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

// formal: blocked — Inspect the original request and returned handle, then bind and save the executing parent. | RPITIT effects and clock | provision_runtime_status_action chooses the exact status or refusal before sampling time. provision_runtime_binding binds the original observations and provision_runtime_saved releases only the successfully saved parent. | fenced_timeout::provision_runtime_binding::post_pod_binding_reads_before_sampling_and_returns_only_the_saved_parent
pub async fn bind_provision_runtime<P: ProvisionRuntimeBindingPort>(
    port: &P,
    request: &P::Request,
    handle: RuntimeHandle,
    image: String,
    generation: u64,
    mut parent: P::Parent,
) -> Result<P::Parent, P::Error> {
    let status = port.status(request, &handle).await;
    let status = match provision_runtime_status_action(status) {
        ProvisionRuntimeStatusAction::Bind(status) => status,
        ProvisionRuntimeStatusAction::Missing => return Err(port.missing_status()),
        ProvisionRuntimeStatusAction::ProviderFailure(error) => {
            return Err(port.provider_failure(error));
        }
    };
    let (binding, high_water) =
        provision_runtime_binding(handle, status.boot_id, image, generation, port.bound_at());
    port.apply(&mut parent, binding, high_water);
    let saved = port.save(&mut parent).await;
    provision_runtime_saved(parent, saved)
}
