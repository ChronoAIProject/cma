use cma_kit_http::outgoing::{bounded_body, BodyError};
use reqwest::Response;
use serde::de::DeserializeOwned;

use super::{protocol::malformed, unavailable, ServiceConnectionError, PROVIDER_UNAVAILABLE};

const PROVIDER_RESPONSE_MAX_BYTES: usize = 1024 * 1024;

// formal: blocked — Bound and decode the exact HTTP response | cma_kit_http::outgoing::bounded_body and serde_json::from_slice | nyxid_body_failure preserves the typed limit/read refusal | provider_decode_preserves_limit_and_read_refusals
pub async fn decode<T: DeserializeOwned>(response: Response) -> Result<T, ServiceConnectionError> {
    let body = bounded_body(response, PROVIDER_RESPONSE_MAX_BYTES, true)
        .await
        .map_err(|error| {
            crate::rules::nyxid_body_failure(
                matches!(error, BodyError::Limit),
                malformed(),
                unavailable(PROVIDER_UNAVAILABLE),
            )
        })?;
    serde_json::from_slice(&body).map_err(|_| malformed())
}
