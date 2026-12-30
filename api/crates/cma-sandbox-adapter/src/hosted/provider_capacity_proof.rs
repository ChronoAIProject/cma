use super::*;
use crate::agent_capacity_recovery::{
    CapacityRecoveryError as Error, CapacityRecoveryNativeProof, CapacityRecoveryRequest,
};
use futures_util::StreamExt as _;

use crate::hosted::provider_capacity_policy::{
    body_chunk_fits, declared_body_fits, proof_status, ProofStatus, PROOF_BYTES,
};

impl ProviderHostedControlTransport {
    // formal: blocked — Fetch and validate the capacity proof before recycling its connection. | reqwest, Tokio timeout, native HTTP transport and Serde | provider_capacity_policy::{proof_status, declared_body_fits, body_chunk_fits} prove refusal mapping and the two response bounds. | capacity_recovery_proof_refuses_http_errors_oversize_and_uncorrelated_bodies
    pub(super) async fn capacity_recovery_proof(
        &self,
        endpoint: &RuntimeEndpoint,
        request: &CapacityRecoveryRequest,
    ) -> Result<CapacityRecoveryNativeProof, Error> {
        let exchange = async {
            let url = endpoint
                .capacity_recovery(&request.target.agent_id)
                .map_err(|_| Error::Unavailable)?;
            if endpoint.native_binding().is_some() {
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
                let proof = decode(&reply.bytes, request)?;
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
            require_success(response.status())?;
            if !declared_body_fits(response.content_length()) {
                return Err(Error::StateUnconfirmed);
            }
            let mut body = response.bytes_stream();
            let mut bytes = Vec::new();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.map_err(|_| Error::Unavailable)?;
                if !body_chunk_fits(bytes.len(), chunk.len()) {
                    return Err(Error::StateUnconfirmed);
                }
                bytes.extend_from_slice(&chunk);
            }
            decode(&bytes, request)
        };
        tokio::time::timeout(CONTROL_DEADLINE, exchange)
            .await
            .map_err(|_| Error::Unavailable)?
    }
}

// formal: blocked — Convert HTTP status to the retained recovery result. | http::StatusCode | provider_capacity_policy::proof_status proves all exact accepted and refusal classes. | capacity_recovery_proof_refuses_http_errors_oversize_and_uncorrelated_bodies
fn require_success(status: http::StatusCode) -> Result<(), Error> {
    match proof_status(status.as_u16()) {
        ProofStatus::Success => Ok(()),
        ProofStatus::Unsupported => Err(Error::Unsupported),
        ProofStatus::IdentityConflict => Err(Error::IdentityConflict),
        ProofStatus::Unavailable => Err(Error::Unavailable),
    }
}

fn decode(
    bytes: &[u8],
    request: &CapacityRecoveryRequest,
) -> Result<CapacityRecoveryNativeProof, Error> {
    let proof: CapacityRecoveryNativeProof =
        serde_json::from_slice(bytes).map_err(|_| Error::StateUnconfirmed)?;
    proof
        .confirmation
        .validate_for(request)
        .map_err(|_| Error::StateUnconfirmed)?;
    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_proof_bounds_and_status_preserve_exact_limits() {
        for status in [200, 204, 299] {
            assert_eq!(
                require_success(http::StatusCode::from_u16(status).unwrap()),
                Ok(())
            );
        }
        for (status, expected) in [
            (199, Error::Unavailable),
            (300, Error::Unavailable),
            (400, Error::IdentityConflict),
            (404, Error::Unsupported),
            (409, Error::IdentityConflict),
            (500, Error::Unavailable),
            (501, Error::Unsupported),
        ] {
            assert_eq!(
                require_success(http::StatusCode::from_u16(status).unwrap()),
                Err(expected)
            );
        }
        assert!(declared_body_fits(None));
        assert!(declared_body_fits(Some(262_144)));
        assert!(!declared_body_fits(Some(262_145)));
        assert!(body_chunk_fits(262_143, 1));
        assert!(body_chunk_fits(262_144, 0));
        assert!(!body_chunk_fits(262_144, 1));
        assert!(!body_chunk_fits(usize::MAX, 1));
    }
}
