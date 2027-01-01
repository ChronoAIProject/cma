use super::*;
use cma_sandbox_adapter::retirement_policy::{
    hosted_retirement_probe_result, retirement_route, RetirementReceiverFields, RetirementRoute,
};

impl AgentSandboxBackend {
    pub(super) async fn challenge_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> Result<bool> {
        let expected = retirement_receiver_fields(&receiver.pod);
        if matches!(retirement_route(Some(expected)), RetirementRoute::Uid) {
            let response = self
                .transport
                .probe_retirement_receiver(
                    handle,
                    request,
                    home,
                    &receiver.owner,
                    Some(&receiver.pod.uid),
                )
                .await?;
            let result = match &response {
                crate::RetirementReceiverProbe::Reachable(pod) => {
                    Some((retirement_receiver_fields(pod), false))
                }
                crate::RetirementReceiverProbe::Unreachable(pod) => {
                    Some((retirement_receiver_fields(pod), true))
                }
                crate::RetirementReceiverProbe::Inconclusive => None,
            };
            return hosted_retirement_probe_result(result, expected).ok_or_else(|| {
                AdapterError::Unavailable("retirement receiver proof is unavailable".into())
            });
        }
        let binding = self
            .client
            .retirement_receiver(handle, request, home)
            .await?;
        if RetirementPod::try_from(&binding)? != receiver.pod {
            return Err(AdapterError::Rejected("retirement receiver changed".into()));
        }
        let unavailable = self
            .transport
            .challenge_retirement_receiver(handle, &binding, &receiver.owner)
            .await?;
        if self
            .client
            .retirement_receiver(handle, request, home)
            .await?
            != binding
        {
            return Err(AdapterError::Rejected("retirement receiver changed".into()));
        }
        Ok(unavailable)
    }
    pub(super) async fn retire_with_proof(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: Option<&RetirementPod>,
    ) -> Result<()> {
        if let Some(receiver) = receiver {
            self.client
                .retire_verified(handle, request, home, Some(receiver))
                .await?;
        } else {
            self.client.retire_suspended(handle, request, home).await?;
        }
        self.forget_assignment(handle);
        self.transport.retire(handle).await
    }
}

// formal: no decision — Borrow the original Pod UID and both optional incarnation fields.
fn retirement_receiver_fields(pod: &RetirementPod) -> RetirementReceiverFields<'_> {
    RetirementReceiverFields {
        uid: &pod.uid,
        container_id: pod.container_id.as_deref(),
        restart_count: pod.restart_count,
    }
}
