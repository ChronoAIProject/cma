//! One fresh graph proof authorizes one status request after exclusive checkout.
use super::super::NativeStatusInspection;
use super::*;
use crate::hosted::inspection_timing;

impl ProviderHostedControlTransport {
    pub(super) async fn inspect_reused_native_status(
        &self,
        inspection: &NativeStatusInspection<'_>,
    ) -> crate::Result<Option<crate::RuntimeInspection>> {
        // Owned status requires the ordinary control path's receiver negotiation.
        if crate::owner_protocol::current_authority().is_some() {
            return Ok(None);
        }
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Ok(None);
        };
        // An independent client's graph cannot authorize this transport's Pod.
        if self.native_transport == NativeRuntimeTransport::Direct
            || !inspection.shares_client(client)
        {
            return Ok(None);
        }
        let handle = inspection.handle();
        let (identity, binding) = self.native_endpoint_state(handle).await;
        let Some(binding) = binding else {
            return Ok(None);
        };
        let (sandbox_id, request_sha256) = inspection.identity()?;
        if identity.sandbox_id.as_ref() != Some(&sandbox_id)
            || identity.request_sha256.as_ref() != Some(&request_sha256)
        {
            return Ok(None);
        }
        let Ok(_request) = self
            .runtime_capacity
            .acquire_request(RuntimeWorkloadClass::Ordinary)
            .await
        else {
            // Retain graph-before-capacity errors on the ordinary path.
            return Ok(None);
        };
        let address = std::net::SocketAddr::new(binding.pod_ip, SUPERVISOR_PORT);
        let endpoint =
            RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                .with_control_token(client.control_token(&binding.sandbox_name))
                .with_native_binding(handle.clone(), binding.clone())
                .with_native_identity(identity);
        let slot = self.native_slot(&endpoint).await?;
        let mut cancelled = slot.cancellation();
        // Keep the checked-out exchange out of the timeout and cancellation state.
        let exchange = Box::pin(async {
            let lease = inspection_timing::measure(
                &sandbox_id,
                "native_http_checkout",
                self.native_checkout(&endpoint, slot.clone()),
            )
            .await?;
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
            if proof.pod() != &binding {
                self.discard_native_incarnation(&endpoint, &slot).await;
                return Err(AdapterError::Rejected(
                    "Sandbox Pod changed before HTTP reuse".into(),
                ));
            }
            lease.current().await?;
            #[cfg(test)]
            Self::test_status_boundary(false);
            let response = inspection_timing::measure(
                &sandbox_id,
                "native_status_exchange",
                self.status_on_native_lease(&endpoint, proof.request(), lease),
            )
            .await?;
            #[cfg(test)]
            Self::test_status_boundary(true);
            inspection.complete(proof, response).await.map(Some)
        });
        tokio::time::timeout(CONTROL_DEADLINE, async {
            tokio::select! { biased;
                _ = cancelled.wait_for(|cancelled| *cancelled) => Err(native_pool::retired()),
                result = exchange => result,
            }
        })
        .await
        .map_err(|_| AdapterError::Unavailable("runtime control request timed out".into()))?
    }
}

#[cfg(test)]
#[path = "native_status_test_support.rs"]
mod test_support;
