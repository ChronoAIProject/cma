use super::*;

impl AgentSandboxBackend {
    pub(super) async fn challenge_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> Result<bool> {
        if receiver.pod.is_uid_only() {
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
            return match response {
                crate::RetirementReceiverProbe::Unreachable(pod) if pod == receiver.pod => Ok(true),
                crate::RetirementReceiverProbe::Reachable(pod) if pod == receiver.pod => Ok(false),
                _ => Err(AdapterError::Unavailable(
                    "retirement receiver proof is unavailable".into(),
                )),
            };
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
