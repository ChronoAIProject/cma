//! Fetch a bounded model catalogue through a caller-configured HTTP client.

use futures_util::StreamExt as _;

pub const MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum CatalogueFetchError {
    InvalidOrigin,
    Timeout,
    Connection,
    Transport,
    Status(u16),
    ResponseTooLarge,
    BodyTimeout,
    ResponseBody,
}

/// Read the catalogue body using the caller's transport and scoped bearer.
pub async fn fetch(
    client: &reqwest::Client,
    origin: &reqwest::Url,
    service: &str,
    bearer: &str,
) -> Result<Vec<u8>, CatalogueFetchError> {
    use CatalogueFetchError::*;

    let mut url = origin.clone();
    url.path_segments_mut()
        .map_err(|_| InvalidOrigin)?
        .extend(["api", "v1", "proxy", "s", service, "models"]);
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .bearer_auth(bearer)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                Timeout
            } else if error.is_connect() {
                Connection
            } else {
                Transport
            }
        })?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(Status(response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BYTES as u64)
    {
        return Err(ResponseTooLarge);
    }
    let mut body = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|error| {
            if error.is_timeout() {
                BodyTimeout
            } else {
                ResponseBody
            }
        })?;
        if body.len().saturating_add(chunk.len()) > MAX_BYTES {
            return Err(ResponseTooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
