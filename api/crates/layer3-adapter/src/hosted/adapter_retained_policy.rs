use super::HostedAdapter;
use crate::hosted::retained_startup_policy::require;
use crate::{Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest};

#[async_trait::async_trait]
impl crate::RetainedStartupPolicyControl for HostedAdapter {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<crate::RetainedStartupPolicyPredecessor> {
        self.inspect_retained_exact(request).await
    }

    // formal: blocked — Route Pod capture using the verified retained Home and the admitted boot. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn capture_retained_runtime_pod(
        &self,
        request: &RuntimeAdoptionRequest,
        boot: &str,
    ) -> Result<Option<crate::RetainedRuntimePod>> {
        self.verify_adoption_home_route(request)?;
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            crate::AdapterError::Rejected("retained Runtime Pod capture requires a Home".into())
        })?;
        let rendered = self.retained_request(request, request.generation)?;
        require(self.backend.as_ref())?
            .capture_retained_runtime_pod(&request.handle, &rendered, home, boot)
            .await
    }

    // formal: blocked — Keep the Home and provider route admitted by the runtime adoption request. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn verify_retained_predecessor_absent(
        &self,
        request: &RuntimeAdoptionRequest,
        stopped: &crate::RetainedStartupPolicyPredecessor,
        captured: &crate::RetainedRuntimePod,
    ) -> Result<()> {
        self.verify_adoption_home_route(request)?;
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            crate::AdapterError::Rejected("retained predecessor requires a Home".into())
        })?;
        require(self.backend.as_ref())?
            .verify_retained_predecessor_absent(&request.handle, home, stopped, captured)
            .await
    }

    // formal: blocked — Route the admitted Home and replacement boot to the native provider. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn observe_retained_replacement(
        &self,
        request: &RuntimeAdoptionRequest,
        captured: &crate::RetainedRuntimePod,
        current_boot: &str,
    ) -> Result<crate::RetainedRuntimeReplacement> {
        self.verify_adoption_home_route(request)?;
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            crate::AdapterError::Rejected("retained replacement requires a Home".into())
        })?;
        let rendered = self.retained_request(request, request.generation)?;
        require(self.backend.as_ref())?
            .observe_retained_replacement(&request.handle, &rendered, home, captured, current_boot)
            .await
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle> {
        self.upgrade_retained_exact(request, next, admission).await
    }

    async fn park_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        self.park_retained_exact(request, admission).await
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<crate::RuntimeStartupPolicyObservation> {
        require(self.backend.as_ref())?
            .verify_retained_startup_policy(handle, readback)
            .await
    }
}
