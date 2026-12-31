//! Read the bounded original provider history response.
use futures_util::StreamExt;

use super::provider_history_policy::{
    history_chunk_fits, history_declared_body_fits, history_http_status, history_io_reason,
    HistoryFailure,
};

#[derive(Debug, PartialEq, Eq)]
pub enum HistoryReadFailure {
    Status(HistoryFailure),
    TooLarge,
    Body(HistoryFailure),
}

// formal: blocked — Read the original history bytes within their status and size limits. | reqwest response and byte stream | Check the raw HTTP status, original declared length and every chunk before append. | hosted_provider_history::history_response_preserves_status_and_the_original_bytes
pub async fn read_history(response: reqwest::Response) -> Result<Vec<u8>, HistoryReadFailure> {
    if let Some(reason) = history_http_status(response.status().as_u16()) {
        return Err(HistoryReadFailure::Status(reason));
    }
    if !history_declared_body_fits(response.content_length()) {
        return Err(HistoryReadFailure::TooLarge);
    }
    let mut bytes = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|error| {
            HistoryReadFailure::Body(history_io_reason(
                error.is_timeout(),
                HistoryFailure::BodyUnavailable,
            ))
        })?;
        if !history_chunk_fits(bytes.len(), chunk.len()) {
            return Err(HistoryReadFailure::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
