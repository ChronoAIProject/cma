use cma_kit_http::outgoing::{bounded_body, BodyError};
use reqwest::Response;
use serde::de::DeserializeOwned;

use super::{malformed, unavailable, ServiceConnectionError, PROVIDER_UNAVAILABLE};

const PROVIDER_RESPONSE_MAX_BYTES: usize = 1024 * 1024;

pub(super) async fn decode<T: DeserializeOwned>(
    response: Response,
) -> Result<T, ServiceConnectionError> {
    let body = bounded_body(response, PROVIDER_RESPONSE_MAX_BYTES, true)
        .await
        .map_err(|error| match error {
            BodyError::Limit => malformed(),
            BodyError::Read(_) => unavailable(PROVIDER_UNAVAILABLE),
        })?;
    serde_json::from_slice(&body).map_err(|_| malformed())
}
