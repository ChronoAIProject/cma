//! Bot API file downloads.
//!
//! `getFile` names a server-side path, and the bytes are served at
//! `/file/bot<token>/<file_path>`: the URL embeds the bot token. Every
//! transport error is stripped of its URL before it is classified, and
//! [`FileError`] carries no strings, so neither errors nor tracing can carry
//! the token. This module has its own error type so the transport does not
//! depend on the media layer that uses it.
use super::{valid_token, TelegramClient};
use cmaeg_core::channel::Secret;
use cmaeg_telegram::files::{parse_file_response, valid_file_path};
pub use cmaeg_telegram::files::{FileError, TelegramFile};
use serde_json::json;
use tokio::time::Instant;

impl TelegramClient {
    /// Resolve a `file_id` to the path its bytes are served at.
    pub async fn get_file(&self, token: &Secret, file_id: &str) -> Result<TelegramFile, FileError> {
        let (status, value) = self
            .call_raw(token, "getFile", &json!({ "file_id": file_id }))
            .await
            .map_err(|_| FileError::Unavailable)?;
        parse_file_response(status.as_u16(), &value)
    }

    /// Start downloading `file_path`; the response body is the file. The
    /// request, body included, ends at `deadline`.
    pub async fn download_file(
        &self,
        token: &Secret,
        file_path: &str,
        deadline: Instant,
    ) -> Result<reqwest::Response, FileError> {
        if !valid_file_path(file_path) || !valid_token(token.as_str()) {
            return Err(FileError::Rejected);
        }
        let url = self
            .origin
            .join(&format!("/file/bot{}/{file_path}", token.as_str()))
            .map_err(|_| FileError::Rejected)?;
        let response = self
            .http
            .get(url)
            .timeout(deadline.saturating_duration_since(Instant::now()))
            .send()
            .await
            .map_err(|error| download_failure(error.without_url()))?;
        match response.status().as_u16() {
            200 => Ok(response),
            404 => Err(FileError::NotFound),
            429 => Err(FileError::RateLimited),
            _ => Err(FileError::Unavailable),
        }
    }
}

/// Classifies a download transport failure. It only receives errors already
/// stripped of their token-bearing URL.
fn download_failure(_error: reqwest::Error) -> FileError {
    FileError::Unavailable
}
