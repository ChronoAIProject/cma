//! One fresh graph proof authorizes one status request after exclusive checkout.
use super::super::NativeStatusInspection;
use super::*;
use crate::hosted::inspection_timing;
use cma_sandbox_adapter::native_status::{
    decode_native_status, native_status_identity_bound, native_status_pod_matches,
    native_status_reuse_allowed, NativeStatusReplyError,
};

pub(super) const NATIVE_STATUS_DEADLINE: Duration = Duration::from_secs(5);

impl ProviderHostedControlTransport {
    pub(super) async fn read_native_boot_before_publication(
        &self,
        handle: &RuntimeHandle,
        expected: &crate::agent_sandbox::PodBinding,
        digest: &str,
        request: &crate::RuntimeStatusRequest,
        boot_id: &str,
    ) -> crate::Result<()> {
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Err(AdapterError::Unsupported(
                "retained runtime boot proof is unavailable".into(),
            ));
        };
        let frame = RequestFrame::RuntimeStatus(request.clone());
        let response = if self.native_transport == NativeRuntimeTransport::Direct {
            if !native_status_pod_matches(&client.pod_binding(handle).await?, expected) {
                return Err(AdapterError::Rejected(
                    "retained runtime receiver changed before boot proof".into(),
                ));
            }
            let address = std::net::SocketAddr::new(expected.pod_ip, SUPERVISOR_PORT);
            let endpoint =
                RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                    .with_control_token(client.control_token(&expected.sandbox_name))
                    .with_direct_receiver(handle, expected);
            self.control_for(Some(handle), &endpoint, &frame).await?
        } else {
            // The probe shares the physical session gate and publishes no serving binding.
            let mut probe = Self::for_agent_sandbox_with_transport(
                client.as_ref().clone(),
                self.native_transport,
            )?;
            probe.native_sessions = self.native_sessions.clone();
            probe
                .bind_native_identity(handle, &request.sandbox_id, digest)
                .await?;
            let lane = native_pool::NativeHttpLane::Status;
            let endpoint = probe.endpoint_for(handle, lane).await?;
            if endpoint
                .native_binding()
                .is_none_or(|(_, current)| !native_status_pod_matches(current, expected))
            {
                return Err(AdapterError::Rejected(
                    "retained runtime receiver changed before boot proof".into(),
                ));
            }
            let ownership = probe
                .acquire_receiver_lease_for_control(&endpoint, &frame)
                .await?;
            let lease = ownership.as_ref().map(ownership::AcquiredLease::as_lease);
            let body = serde_json::to_vec(&frame)
                .map_err(|_| AdapterError::Rejected("runtime status request is invalid".into()))?;
            probe
                .exchange_on_receiver(&endpoint, lease, None, || async {
                    let reply = tokio::time::timeout(
                        NATIVE_STATUS_DEADLINE,
                        probe.native_http_for(
                            &endpoint,
                            http::Method::POST,
                            endpoint.control()?,
                            body,
                            8192,
                            (lane, RuntimeWorkloadClass::Ordinary),
                        ),
                    )
                    .await
                    .map_err(|_| {
                        AdapterError::Unavailable("retained runtime status timed out".into())
                    })??;
                    decode_native_status(reply.status, &reply.bytes).map_err(|error| match error {
                        NativeStatusReplyError::Refused => {
                            AdapterError::Unavailable("retained runtime status was refused".into())
                        }
                        NativeStatusReplyError::Invalid => {
                            AdapterError::Rejected("retained runtime status is invalid".into())
                        }
                    })
                })
                .await?
        };
        let ResponseFrame::RuntimeStatus(status) = response else {
            return Err(AdapterError::Rejected(
                "retained runtime status was not returned".into(),
            ));
        };
        status.validate_for(request)?;
        if !cma_sandbox_adapter::hosted_provider_binding_state::binding_identity_matches(
            &status.boot_id,
            boot_id,
        ) || !native_status_pod_matches(&client.pod_binding(handle).await?, expected)
        {
            return Err(AdapterError::Rejected(
                "retained runtime boot or Pod changed".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn inspect_reused_native_status(
        &self,
        inspection: &NativeStatusInspection<'_>,
    ) -> crate::Result<Option<crate::RuntimeInspection>> {
        // Owned status requires the ordinary control path's receiver negotiation.
        let owned = crate::owner_protocol::current_authority().is_some();
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Ok(None);
        };
        // An independent client's graph cannot authorize this transport's Pod.
        if !native_status_reuse_allowed(
            owned,
            self.native_transport == NativeRuntimeTransport::Direct,
            inspection.shares_client(client),
        ) {
            return Ok(None);
        }
        let handle = inspection.handle();
        let lane = native_pool::NativeHttpLane::Status;
        let (identity, binding) = self.native_endpoint_state_for(handle, lane).await;
        let Some(binding) = binding else {
            return Ok(None);
        };
        let (sandbox_id, request_sha256) = inspection.identity()?;
        if !native_status_identity_bound(
            identity.sandbox_id.as_deref(),
            identity.request_sha256.as_deref(),
            &sandbox_id,
            &request_sha256,
        ) {
            return Ok(None);
        }
        let address = std::net::SocketAddr::new(binding.pod_ip, SUPERVISOR_PORT);
        let endpoint =
            RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                .with_control_token(client.control_token(&binding.sandbox_name))
                .with_native_binding(handle.clone(), binding.clone())
                .with_native_identity(identity);
        tokio::time::timeout(
            NATIVE_STATUS_DEADLINE,
            self.inspect_native_status_on_slot(inspection, &sandbox_id, endpoint, &binding),
        )
        .await
        .map_err(|_| AdapterError::Unavailable("runtime status request timed out".into()))?
    }

    async fn inspect_native_status_on_slot(
        &self,
        inspection: &NativeStatusInspection<'_>,
        sandbox_id: &str,
        endpoint: RuntimeEndpoint,
        binding: &crate::agent_sandbox::PodBinding,
    ) -> crate::Result<Option<crate::RuntimeInspection>> {
        let (_wake, slot) = {
            let slot = self
                .native_slot_for(&endpoint, native_pool::NativeHttpLane::Status)
                .await?;
            (native_pool::session::NotifyOnDrop(slot.wake_handle()), slot)
        };
        let mut cancelled = slot.cancellation();
        // Keep the checked-out exchange out of the timeout and cancellation state.
        let exchange = Box::pin(async {
            let lease = inspection_timing::measure(
                sandbox_id,
                "native_http_checkout",
                self.native_checkout(&endpoint, slot.clone()),
            )
            .await?;
            let Ok(_request) = self
                .runtime_capacity
                .acquire_request(RuntimeWorkloadClass::Ordinary)
                .await
            else {
                // Retain graph-before-capacity errors on the ordinary path.
                if lease.connection.is_some() {
                    let _ = lease.recycle().await;
                }
                return Ok(None);
            };
            if lease
                .connection
                .as_ref()
                .is_none_or(|connection| connection.sender.is_closed())
            {
                // New streams retain their existing pre/post-open observations.
                return Ok(None);
            }
            // No earlier observation or queued request can supply this proof.
            let Some(proof) = inspection.prove().await? else {
                return Ok(None);
            };
            if !native_status_pod_matches(proof.pod(), binding) {
                self.discard_native_incarnation(&endpoint, &slot).await;
                return Err(AdapterError::Rejected(
                    "Sandbox Pod changed before HTTP reuse".into(),
                ));
            }
            lease.current().await?;
            #[cfg(test)]
            Self::test_status_boundary(false);
            let response = inspection_timing::measure(
                sandbox_id,
                "native_status_exchange",
                self.status_on_native_lease(&endpoint, proof.request(), lease),
            )
            .await?;
            #[cfg(test)]
            Self::test_status_boundary(true);
            inspection.complete(proof, response).await.map(Some)
        });
        tokio::select! { biased;
            _ = cancelled.wait_for(|cancelled| *cancelled) => Err(native_pool::retired()),
            result = exchange => result,
        }
    }
}

#[cfg(test)]
#[path = "native_status_test_support.rs"]
mod test_support;
