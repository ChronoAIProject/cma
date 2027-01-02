use super::*;

#[async_trait::async_trait]
impl crate::hosted::HostedRetainedStartupPolicy for RuntimeBackends {
    async fn inspect_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<crate::RetainedStartupPolicyPredecessor> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .inspect_retained_startup_policy(handle, request, home)
            .await
    }

    // formal: blocked — Scope Pod capture to the retained handle's provider. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn capture_retained_runtime_pod(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        boot: &str,
    ) -> Result<Option<crate::RetainedRuntimePod>> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .capture_retained_runtime_pod(handle, request, home, boot)
            .await
    }

    // formal: blocked — Ask the provider identified by the retained handle for complete Pod absence. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn verify_retained_predecessor_absent(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        stopped: &crate::RetainedStartupPolicyPredecessor,
        captured: &crate::RetainedRuntimePod,
    ) -> Result<()> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .verify_retained_predecessor_absent(handle, home, stopped, captured)
            .await
    }

    // formal: blocked — Ask the provider identified by the retained handle to confirm the replacement. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::retained_workspace_stop_checks_the_captured_pod_after_backend_restart
    async fn observe_retained_replacement(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        captured: &crate::RetainedRuntimePod,
        current_boot: &str,
    ) -> Result<crate::RetainedRuntimeReplacement> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .observe_retained_replacement(handle, request, home, captured, current_boot)
            .await
    }

    async fn upgrade_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .upgrade_retained_policy_with_home(handle, previous, next, home, admission)
            .await
    }

    async fn park_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .park_retained_policy_with_home(handle, previous, home, admission)
            .await
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<crate::RuntimeStartupPolicyObservation> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .verify_retained_startup_policy(handle, readback)
            .await
    }
}
