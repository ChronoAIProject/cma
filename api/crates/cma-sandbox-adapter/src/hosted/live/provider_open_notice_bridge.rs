use cma_sandbox_adapter::{
    hosted_open_notice::open_notice_identity_matches, provider_tool_policy::provider_tool_input,
};

use super::*;

impl ProviderHostedControlTransport {
    // formal: blocked — Read and validate the original pending open notice on the held receiver. | Owner task scope, retained provider binding and authenticated HTTP | Check provider_tool_input and open_notice_identity_matches before the existing receiver exchange and exact receipt. | v4_open_notice_posts_to_the_literal_path_after_ownership_confirmation
    pub(in crate::hosted) async fn read_pending_open_notice(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        use super::super::super::provider_http::decode_mutation_failure;
        use super::super::control::guarded_close_telemetry::decode_guarded_mutation;
        use crate::wire::v4::{MutationRefusal, ReadOpenAgentNoticeReceipt};

        let authority = provider_tool_input(crate::owner_protocol::current_authority())
            .map_err(|()| AdapterError::AccessRevoked)?;
        let provenance = provider_tool_input(request.provenance.as_ref())
            .map_err(|()| AdapterError::AccessRevoked)?;
        let slot = &request.request.slot;
        if !open_notice_identity_matches(authority.owner().agent_id.as_str(), slot.as_str())
            || !open_notice_identity_matches(
                self.binding(handle).await?.sandbox_id.as_str(),
                provenance.runtime.sandbox_id.as_str(),
            )
        {
            return Err(AdapterError::AccessRevoked);
        }
        let endpoint = self.endpoint(handle).await?;
        let receiver = self.acquire_receiver_lease(&endpoint, None).await?;
        let url = endpoint.open_notice()?;
        let body = serde_json::to_vec(request).map_err(|_| {
            AdapterError::Rejected("Open notice request could not be encoded".into())
        })?;
        let (status, bytes) = self
            .exchange_on_receiver(
                &endpoint,
                receiver
                    .as_ref()
                    .map(super::super::ownership::AcquiredLease::as_lease),
                Some(slot),
                || self.mutation_http(&endpoint, url, body, None),
            )
            .await?;
        if let Some(failure) = decode_mutation_failure(status, &bytes, false, None) {
            return Err(failure);
        }
        let operation = &request.request.rt_op_id;
        let result = match decode_guarded_mutation::<ReadOpenAgentNoticeReceipt>(
            &endpoint,
            "read_open_agent_notice",
            operation,
            request.authority_fence,
            status,
            &bytes,
            |receipt| {
                if open_notice_identity_matches(operation.as_str(), receipt.rt_op_id.as_str()) {
                    Ok(())
                } else {
                    Err(AdapterError::Rejected(
                        "Open notice has a different operation".into(),
                    ))
                }
            },
        )? {
            Ok(receipt) => Ok(receipt),
            Err(MutationRefusal::StaleFence { current_fence }) => {
                Err(AdapterError::StaleFence { current_fence })
            }
        }?;
        self.park_receiver_lease(Some(handle), &endpoint, receiver)
            .await;
        Ok(result)
    }
}
