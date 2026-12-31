//! Bounded capacity proof replies from the supervisor.

use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryError as Error, CapacityRecoveryNativeProof, CapacityRecoveryRequest,
};
use futures_util::StreamExt as _;

use super::provider_capacity_policy::{
    body_chunk_fits, capacity_proof_status_result, declared_body_fits, proof_status,
};

// formal: blocked — Read an HTTP proof under the original status and byte limits. | reqwest response and byte stream | Check status before length, check every chunk before append, and validate the decoded confirmation. | hosted_capacity_proof::provider_http_proof_keeps_status_size_and_confirmation_order
pub async fn read_provider_proof(
    response: reqwest::Response,
    request: &CapacityRecoveryRequest,
) -> Result<CapacityRecoveryNativeProof, Error> {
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
}

// formal: blocked — Preserve the original result for the observed HTTP status. | http::StatusCode | Apply proof_status and capacity_proof_status_result to its raw code. | hosted_capacity_proof::capacity_proof_bounds_and_status_preserve_exact_limits
pub fn require_success(status: http::StatusCode) -> Result<(), Error> {
    capacity_proof_status_result(proof_status(status.as_u16()))
}

// formal: blocked — Decode the original proof and check its confirmation. | serde_json::from_slice | Run the Wire confirmation rule on the decoded confirmation and the original request. | hosted_capacity_proof::provider_http_proof_keeps_status_size_and_confirmation_order
pub fn decode(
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
