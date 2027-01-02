//! Connect cold runtime readback and progress to the live provider and store.

use cma_operation_runner::fenced_timeout::provision_runtime_binding::ProvisionRuntimeBindingPort;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::{
    AdapterError, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus, SandboxAdapter,
};

use super::{provider_failure, save_progress, MongoSandboxStore, OperationContext, PhaseBError};

pub(super) struct RuntimeBindingEffects<'a> {
    pub(super) adapter: &'a dyn SandboxAdapter,
    pub(super) store: &'a MongoSandboxStore,
    pub(super) ctx: &'a OperationContext,
}

impl ProvisionRuntimeBindingPort for RuntimeBindingEffects<'_> {
    type Request = RuntimeProvisionRequest;
    type Parent = Sandbox;
    type ProviderError = AdapterError;
    type Error = PhaseBError;

    // formal: blocked — Read status for the exact dispatched specification, returned handle and dispatched generation. | provider future | The existing status helper validates the original request and status. | sandbox::worker::home::runtime_binding::tests::post_pod_status_refusals_skip_progress_and_stale_save_drops_the_binding
    async fn status(
        &self,
        request: &RuntimeProvisionRequest,
        handle: &RuntimeHandle,
    ) -> Result<Option<RuntimeStatus>, AdapterError> {
        crate::sandbox::runtime_attachment::provisioned_runtime_status(
            self.adapter,
            &request.spec,
            handle,
            request.generation,
        )
        .await
    }

    // formal: blocked — Apply the existing Create provider error mapping to the exact returned error. | shared provider error classifier | provision_provider_failure selects the legacy disposition from the original AdapterError; the status rule forwards it unchanged. | sandbox::worker::home::runtime_binding::tests::post_pod_status_refusals_skip_progress_and_stale_save_drops_the_binding
    fn provider_failure(&self, error: AdapterError) -> PhaseBError {
        provider_failure(self.ctx, error)
    }

    // formal: no decision — Construct the fixed refusal for an absent status.
    fn missing_status(&self) -> PhaseBError {
        PhaseBError::Fatal
    }

    // formal: blocked — Sample the original binding timestamp. | local clock | The Runner samples once, after a successful status read and before saving. | sandbox::worker_tests::home_tests::preflight_takeover::outstanding_home_post_and_scoped_absence_never_grant_a_second_post
    fn bound_at(&self) -> String {
        layer2_core::now_rfc3339()
    }

    // formal: no decision — Assign the supplied binding and its high water to the same parent.
    fn apply(&self, parent: &mut Sandbox, binding: RuntimeBinding, high_water: u64) {
        parent.runtime = Some(binding);
        parent.lifecycle.runtime_generation_high_water = high_water;
    }

    // formal: blocked — Save progress on the same bound parent under the executing context. | MongoDB future | The existing save controls revision, timestamp and write-outcome mapping. | sandbox::worker::home::runtime_binding::tests::post_pod_status_refusals_skip_progress_and_stale_save_drops_the_binding
    async fn save(&self, parent: &mut Sandbox) -> Result<(), PhaseBError> {
        save_progress(self.store, self.ctx, parent, None).await
    }
}

#[cfg(test)]
#[path = "runtime_binding/tests.rs"]
mod tests;
