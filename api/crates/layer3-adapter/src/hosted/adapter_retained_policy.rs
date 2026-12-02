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
        let previous = self.retained_request(request, request.generation)?;
        let home = request.spec.home_volume.as_deref().ok_or_else(|| {
            crate::AdapterError::Rejected("retained policy parking requires a home".into())
        })?;
        self.verify_spec_home(&request.spec).await?;
        self.verify_adoption_home_route(request)?;
        require(self.backend.as_ref())?
            .park_retained_policy_with_home(&request.handle, &previous, home, admission)
            .await?;
        self.states.lock().await.remove(&request.handle);
        self.verify_spec_home(&request.spec).await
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
