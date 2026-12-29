use cma_kit_http::outgoing::{bounded_body, BodyError};
use layer2_core::profiles::authoring::AuthoringSourceError;
use serde::de::DeserializeOwned;

pub(super) const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

pub(super) fn client() -> Result<reqwest::Client, String> {
    cma_kit_http::outgoing::no_redirect_client()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("CMA-profile-authoring/1.0")
        .build()
        .map_err(|_| "profile authoring HTTP client is not usable".into())
}

pub(super) async fn json<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, AuthoringSourceError> {
    let body = bounded_body(response, MAX_RESPONSE_BYTES, false)
        .await
        .map_err(|error| match error {
            BodyError::Limit => invalid("response exceeds the byte limit"),
            BodyError::Read(_) => unavailable("response read failed"),
        })?;
    serde_json::from_slice(&body).map_err(|_| invalid("response is not valid JSON"))
}

pub(super) fn unavailable(detail: &str) -> AuthoringSourceError {
    AuthoringSourceError::Unavailable(detail.into())
}

pub(super) fn invalid(detail: &str) -> AuthoringSourceError {
    AuthoringSourceError::InvalidResponse(detail.into())
}
