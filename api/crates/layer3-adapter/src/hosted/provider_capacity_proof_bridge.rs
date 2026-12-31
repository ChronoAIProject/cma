use cma_sandbox_adapter::{
    provider_capacity_policy::{native_recycle_proof, use_native_capacity_transport, PROOF_BYTES},
    provider_capacity_proof::{decode, read_provider_proof, require_success},
};

use super::*;
use crate::agent_capacity_recovery::{
    CapacityRecoveryError as Error, CapacityRecoveryNativeProof, CapacityRecoveryRequest,
};

impl ProviderHostedControlTransport {
    // formal: blocked — Fetch a capacity proof on the original transport and deadline. | reqwest, Tokio timeout and native HTTP transport | Check the observed binding, HTTP status, Wire confirmation and native connection disposition before reuse. | hosted::provider_transport::tests::capacity_recovery::capacity_recovery_proof_refuses_http_errors_oversize_and_uncorrelated_bodies
    pub(super) async fn capacity_recovery_proof(
        &self,
        endpoint: &RuntimeEndpoint,
        request: &CapacityRecoveryRequest,
    ) -> Result<CapacityRecoveryNativeProof, Error> {
        let exchange = async {
            let url = endpoint
                .capacity_recovery(&request.target.agent_id)
                .map_err(|_| Error::Unavailable)?;
            if use_native_capacity_transport(endpoint.native_binding()) {
                let body = serde_json::to_vec(request).map_err(|_| Error::IdentityConflict)?;
                let reply = self
                    .native_http_for(
                        endpoint,
                        http::Method::POST,
                        url,
                        body,
                        PROOF_BYTES,
                        (
                            native_pool::NativeHttpLane::Control,
                            RuntimeWorkloadClass::Continuity,
                        ),
                    )
                    .await
                    .map_err(|_| Error::Unavailable)?;
                require_success(reply.status)?;
                let decoded = decode(&reply.bytes, request);
                let (reply, proof) = native_recycle_proof(reply, decoded)?;
                reply.recycle().await.map_err(|_| Error::Unavailable)?;
                return Ok(proof);
            }
            let (header, token) = self.auth_header(endpoint);
            let response = self
                .http
                .post(url)
                .header(header, token)
                .json(request)
                .send()
                .await
                .map_err(|_| Error::Unavailable)?;
            read_provider_proof(response, request).await
        };
        tokio::time::timeout(CONTROL_DEADLINE, exchange)
            .await
            .map_err(|_| Error::Unavailable)?
    }
}
