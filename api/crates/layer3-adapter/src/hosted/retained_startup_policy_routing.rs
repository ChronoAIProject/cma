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

    // formal: blocked — Ask the provider identified by the retained handle for complete Pod absence. | provider routing and API | retained_receiver::replacement_requires_a_single_owned_pod
    async fn verify_retained_predecessor_absent(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        stopped: &crate::RetainedStartupPolicyPredecessor,
    ) -> Result<()> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .verify_retained_predecessor_absent(handle, home, stopped)
            .await
    }

    // formal: blocked — Ask the provider identified by the retained handle to confirm the replacement. | provider routing and API | retained_receiver::replacement_requires_a_single_owned_pod
    async fn observe_retained_replacement(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        previous_generation: u64,
        current_boot: &str,
    ) -> Result<crate::RetainedRuntimeReplacement> {
        crate::hosted::retained_startup_policy::require(self.for_handle(handle)?)?
            .observe_retained_replacement(handle, request, home, previous_generation, current_boot)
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
