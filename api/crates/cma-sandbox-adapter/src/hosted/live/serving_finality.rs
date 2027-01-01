//! Exact finality checks shared by the hosted adapter lifecycle dispatch.
use super::*;
use cma_sandbox_adapter::hosted_finality;

impl HostedAdapter {
    pub(super) async fn finalize_runtime_exact(
        &self,
        original: &crate::RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> crate::Result<crate::RuntimeFinalityReceipt> {
        hosted_finality::finalize(
            operation_id,
            self.backend.finalize_runtime(original, operation_id),
            |receipt| receipt.validate().map_err(Into::into),
            |receipt| receipt.original() == original,
            |receipt| receipt.delete_operation_id(),
            async {
                self.states.lock().await.remove(original.handle());
            },
        )
        .await
    }

    async fn retire_exact(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        receiver: Option<&crate::RetirementPod>,
    ) -> crate::Result<()> {
        let rendered = self.retained_request(request, request.generation)?;
        self.verify_adoption_home_route(request)?;
        let home = request.spec.home_volume.as_ref().ok_or_else(|| {
            AdapterError::Rejected("retirement requires the original home".into())
        })?;
        home.validate_for(&request.spec.sandbox_id)?;
        cma_sandbox_adapter::hosted_finality::retire(
            self.backend
                .retire_verified(&request.handle, &rendered, home, receiver),
            async {
                self.states.lock().await.remove(&request.handle);
            },
        )
        .await
    }

    pub(super) async fn verify_retired_exact(
        &self,
        request: &crate::RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        self.verify_adoption_home_route(request)?;
        let home = request.spec.home_volume.as_ref().ok_or_else(|| {
            AdapterError::Rejected("retirement requires the original home".into())
        })?;
        home.validate_for(&request.spec.sandbox_id)?;
        self.backend.verify_retired(&request.handle, home).await
    }

    pub(super) async fn teardown_retained_exact(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<()> {
        cma_sandbox_adapter::hosted_finality::retire(
            self.backend.teardown_retained(handle),
            async {
                self.states.lock().await.remove(handle);
            },
        )
        .await
    }
}

#[async_trait::async_trait]
impl crate::RuntimeRetirement for HostedAdapter {
    async fn probe_retirement_receiver(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        owner: &crate::owner_protocol::TransportOwner,
    ) -> crate::Result<crate::RetirementReceiverProbe> {
        self.verify_adoption_home_route(request)?;
        let rendered = self.retained_request(request, request.generation)?;
        let home = request.spec.home_volume.as_ref().ok_or_else(|| {
            AdapterError::Rejected("retirement requires the original home".into())
        })?;
        self.backend
            .probe_retirement_receiver(&request.handle, &rendered, home, owner)
            .await
    }

    async fn challenge_retirement_receiver(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> crate::Result<bool> {
        let rendered = self.retained_request(request, request.generation)?;
        self.verify_adoption_home_route(request)?;
        if !cma_sandbox_adapter::hosted_access::retirement_target(
            &request.handle.0,
            &receiver.runtime.0,
        ) {
            return Err(AdapterError::Rejected(
                "retirement receiver belongs to another runtime".into(),
            ));
        }
        let home = request.spec.home_volume.as_ref().ok_or_else(|| {
            AdapterError::Rejected("retirement requires the original home".into())
        })?;
        self.backend
            .challenge_retirement_receiver(&request.handle, &rendered, home, receiver)
            .await
    }

    async fn retire_unreachable(
        &self,
        request: &crate::RuntimeAdoptionRequest,
        receiver: &crate::RetirementPod,
    ) -> crate::Result<()> {
        self.retire_exact(request, Some(receiver)).await
    }
    async fn suspend_for_retirement(
        &self,
        request: &crate::RuntimeAdoptionRequest,
    ) -> crate::Result<()> {
        self.suspend_exact(request, false).await?;
        let rendered = self.retained_request(request, request.generation)?;
        self.backend
            .verify_suspended_with_home(
                &request.handle,
                &rendered,
                request.spec.home_volume.as_deref(),
                true,
            )
            .await
    }
    async fn retire_suspended(&self, request: &crate::RuntimeAdoptionRequest) -> crate::Result<()> {
        self.retire_exact(request, None).await
    }
    async fn verify_retired(&self, request: &crate::RuntimeAdoptionRequest) -> crate::Result<()> {
        self.verify_retired_exact(request).await
    }
    async fn release_idle_transport(&self, handle: &RuntimeHandle) {
        self.backend.release_idle_transport(handle).await;
    }
}
