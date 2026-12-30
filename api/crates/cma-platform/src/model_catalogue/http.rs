//! Fetch a bounded model catalogue through a caller-configured HTTP client.

use futures_util::StreamExt as _;

pub use crate::rules::MAX_CATALOGUE_BODY_BYTES as MAX_BYTES;
use crate::rules::{
    catalogue_http_chunk_allowed, catalogue_http_length_allowed, catalogue_http_status_allowed,
};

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
    let status = response.status().as_u16();
    if !catalogue_http_status_allowed(status) {
        return Err(Status(status));
    }
    if !catalogue_http_length_allowed(response.content_length()) {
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
        if !catalogue_http_chunk_allowed(body.len(), chunk.len()) {
            return Err(ResponseTooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
